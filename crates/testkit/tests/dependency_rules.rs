//! Tests that the workspace crates obey the dependency rules between types, engine, providers, frontends, plugins and
//! AI.

use std::process::Command;

use serde_json::Value;

const PROVIDER_MAY_USE: [&str; 4] = ["rmlx-types", "rmlx-tools", "rmlx-net", "rmlx-telegram"];
const PLUGIN_MAY_USE: [(&str, &[&str]); 3] = [
    ("rmlx-plugin-api", &[]),
    ("rmlx-plugin-template", &["rmlx-plugin-api"]),
    ("rmlx-plugin-host", &["rmlx-types", "rmlx-plugin-api", "rmlx-net", "rmlx-store", "rmlx-tools"]),
];

fn violations(metadata: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let Some(packages) = metadata.get("packages").and_then(Value::as_array) else {
        return vec!["metadata has no packages".to_owned()];
    };
    for package in packages {
        let name = package.get("name").and_then(Value::as_str).unwrap_or_default();
        let manifest = package.get("manifest_path").and_then(Value::as_str).unwrap_or_default().replace('\\', "/");
        let deps = package.get("dependencies").and_then(Value::as_array).into_iter().flatten();
        for dep in deps {
            let dep_name = dep.get("name").and_then(Value::as_str).unwrap_or_default();
            let is_dev = dep.get("kind").and_then(Value::as_str) == Some("dev");
            if !dep_name.starts_with("rmlx") || is_dev {
                continue;
            }
            if manifest.contains("/crates/providers/") && !PROVIDER_MAY_USE.contains(&dep_name) {
                out.push(format!("provider {name} depends on {dep_name}; allowed: {PROVIDER_MAY_USE:?}"));
            }
            if name.starts_with("rmlx-frontend-") && dep_name.starts_with("rmlx-provider-") {
                out.push(format!("frontend {name} depends on provider {dep_name}"));
            }
            if let Some((_, allowed)) = PLUGIN_MAY_USE.iter().find(|(plugin, _)| *plugin == name)
                && !allowed.contains(&dep_name)
            {
                out.push(format!("{name} depends on {dep_name}; allowed: {allowed:?}"));
            }
            if dep_name == "rmlx-plugin-host" && (name == "rmlx-engine" || name.starts_with("rmlx-frontend-")) {
                out.push(format!("{name} depends on rmlx-plugin-host"));
            }
            if dep_name == "rmlx-ai" && (name.starts_with("rmlx-frontend-") || name == "rmlx-plugin-host") {
                out.push(format!("{name} depends on rmlx-ai"));
            }
            if name == "rmlx-ai" && (dep_name.starts_with("rmlx-provider-") || dep_name == "rmlx-plugin-host") {
                out.push(format!("rmlx-ai depends on {dep_name}"));
            }
            if name == "rmlx-types" {
                out.push(format!("rmlx-types depends on workspace crate {dep_name}"));
            }
            if name == "rmlx-telegram" && dep_name != "rmlx-types" {
                out.push(format!("rmlx-telegram depends on {dep_name}; allowed: rmlx-types"));
            }
        }
    }
    out
}

fn package(name: &str, manifest: &str, deps: &[(&str, Option<&str>)]) -> Value {
    let deps: Vec<Value> = deps.iter().map(|(dep, kind)| serde_json::json!({ "name": dep, "kind": kind })).collect();
    serde_json::json!({ "name": name, "manifest_path": manifest, "dependencies": deps })
}

#[test]
fn a_provider_depending_on_engine_is_refused() {
    let metadata = serde_json::json!({ "packages": [
        package("rmlx-provider-aria2", "/r/crates/providers/aria2/Cargo.toml", &[("rmlx-engine", None)]),
    ]});
    assert_eq!(violations(&metadata).len(), 1);
}

#[test]
fn allowed_and_dev_dependencies_pass() {
    let metadata = serde_json::json!({ "packages": [
        package(
            "rmlx-provider-http",
            "C:\\r\\crates\\providers\\http\\Cargo.toml",
            &[("rmlx-types", None), ("rmlx-net", None), ("rmlx-testkit", Some("dev"))],
        ),
    ]});
    assert!(violations(&metadata).is_empty());
}

#[test]
fn frontends_and_types_rules_are_enforced() {
    let metadata = serde_json::json!({ "packages": [
        package("rmlx-frontend-web", "/r/crates/frontend-web/Cargo.toml", &[("rmlx-provider-torrent", None)]),
        package("rmlx-types", "/r/crates/types/Cargo.toml", &[("rmlx-store", None)]),
    ]});
    assert_eq!(violations(&metadata).len(), 2);
}

#[test]
fn rmlx_telegram_uses_only_types_and_providers_may_use_it() {
    let metadata = serde_json::json!({ "packages": [
        package("rmlx-telegram", "/r/crates/telegram/Cargo.toml", &[("rmlx-types", None), ("rmlx-engine", None)]),
        package("rmlx-provider-tg-transfer", "/r/crates/providers/tg-transfer/Cargo.toml", &[("rmlx-telegram", None)]),
    ]});
    assert_eq!(violations(&metadata), ["rmlx-telegram depends on rmlx-engine; allowed: rmlx-types"]);
}

#[test]
fn plugin_rules_are_enforced() {
    let metadata = serde_json::json!({ "packages": [
        package("rmlx-engine", "/r/crates/engine/Cargo.toml", &[("rmlx-plugin-host", None)]),
        package("rmlx-plugin-api", "/r/crates/plugin-api/Cargo.toml", &[("rmlx-types", None)]),
        package("rmlx-plugin-host", "/r/crates/plugin-host/Cargo.toml", &[("rmlx-net", None), ("rmlx-store", None)]),
    ]});
    assert_eq!(violations(&metadata).len(), 2);
}

#[test]
fn ai_rules_are_enforced() {
    let metadata = serde_json::json!({ "packages": [
        package("rmlx-frontend-web", "/r/crates/frontend-web/Cargo.toml", &[("rmlx-ai", None)]),
        package("rmlx-ai", "/r/crates/ai/Cargo.toml", &[("rmlx-engine", None), ("rmlx-provider-http", None)]),
    ]});
    assert_eq!(
        violations(&metadata),
        ["rmlx-frontend-web depends on rmlx-ai", "rmlx-ai depends on rmlx-provider-http"]
    );
}

#[test]
fn the_workspace_follows_the_rules() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--no-deps", "--offline"])
        .current_dir(root)
        .output()
        .expect("cargo metadata runs");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let metadata: Value = serde_json::from_slice(&output.stdout).expect("cargo metadata prints JSON");
    assert_eq!(violations(&metadata), Vec::<String>::new());
}
