//! Tests the mock host on the echo plugin: command checks, AI permission and kind mismatch.

#![cfg(test)]

use std::path::Path;

use rmlx_plugin_template::types::{ErrorKind, Invocation};
use rmlx_plugin_template::{Mock, build};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../plugin-host/tests/fixtures");

fn echo() -> Mock {
    let wasm = build(&Path::new(FIXTURES).join("Cargo.toml"), "echo").unwrap();
    Mock::load(&wasm, &std::fs::read_to_string(Path::new(FIXTURES).join("echo/plugin.toml")).unwrap()).unwrap()
}

fn invocation(args: &str) -> Invocation {
    Invocation { command: "echo".into(), args: args.into(), user: 1, attachment: None }
}

#[tokio::test]
async fn echo_passes_the_command_checks() {
    let mut mock = echo();
    let reply = mock.invoke(&invocation("<hi>"), None).await.unwrap().unwrap();
    assert_eq!(reply.text, "<b>echo</b>: &lt;hi&gt;");
    assert_eq!(mock.fakes.logs.len(), 1);
    mock.check_command(&invocation("hi")).await.unwrap();
}

#[tokio::test]
async fn a_foreign_button_fails_naming_the_rule() {
    let error = echo().check_command(&invocation("foreign")).await.unwrap_err();
    assert!(error.starts_with("buttons_carry_its_name:"), "{error}");
}

#[tokio::test]
async fn ai_complete_gets_the_recorded_answer_and_needs_the_permission() {
    let wasm = build(&Path::new(FIXTURES).join("Cargo.toml"), "probe").unwrap();
    let manifest = std::fs::read_to_string(Path::new(FIXTURES).join("probe/plugin.toml")).unwrap();
    let mut mock = Mock::load(&wasm, &manifest).unwrap();
    mock.fakes.complete("count", "3");
    let invocation = Invocation { command: "probe".into(), args: "ai count".into(), user: 1, attachment: None };
    let reply = mock.invoke(&invocation, None).await.unwrap().unwrap();
    assert_eq!(reply.text, "3");
    assert_eq!(mock.fakes.prompts, ["count"]);

    let mut mock = Mock::load(&wasm, &manifest.replace(", \"ai\"", "")).unwrap();
    let error = mock.invoke(&invocation, None).await.unwrap().unwrap_err();
    assert_eq!((error.kind, error.key.as_str()), (ErrorKind::Refused, "plugin_refused"), "{}", error.detail);
    assert!(mock.fakes.prompts.is_empty());
}

#[test]
fn a_plugin_of_another_kind_is_refused_at_load() {
    let wasm = build(&Path::new(FIXTURES).join("Cargo.toml"), "echo").unwrap();
    let manifest = "name = \"echo\"\nversion = \"0.1.0\"\nkind = \"search\"\napi = \"0.3\"\n";
    let mut mock = Mock::load(&wasm, manifest).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
    assert!(runtime.block_on(mock.kinds()).is_err());
}
