//! Checks that every `tests/scenarios/*.toml` user journey is well formed and that a bad one is refused.

use std::fs;
use std::path::{Path, PathBuf};

use rmlx_frontend_telegram::dispatch::callback::Data;
use toml::{Table, Value};

const TRACKS: &[&str] = &["tg", "router", "tasks", "status", "access", "admin", "system"];

fn check(file: &str, source: &str, snapshots: &[String]) -> Result<(), String> {
    let table: Table = source.parse().map_err(|e: toml::de::Error| e.message().to_owned())?;
    if !TRACKS.iter().any(|t| file.strip_prefix(t).and_then(|r| r.strip_prefix('-')).is_some_and(|r| !r.is_empty())) {
        return Err("the file isn't named `<track>-<flow>.toml`".into());
    }
    if table.get("name").and_then(Value::as_str) != Some(file) {
        return Err(format!("`name` must be `{file}`"));
    }
    if let Some(key) = table.keys().find(|k| !["name", "config", "step"].contains(&k.as_str())) {
        return Err(format!("unknown key `{key}`"));
    }
    if let Some(config) = table.get("config") {
        config.as_str().ok_or("`config` isn't a string")?.parse::<Table>().map_err(|e| format!("`config`: {e}"))?;
    }
    let steps = table.get("step").and_then(Value::as_array).filter(|s| !s.is_empty()).ok_or("no `[[step]]`")?;
    for (n, step) in (1..).zip(steps) {
        let Some((kind, value)) = step.as_table().filter(|t| t.len() == 1).and_then(|t| t.iter().next()) else {
            return Err(format!("step {n}: needs exactly one of send, expect, press or wait"));
        };
        if kind == "wait" {
            value.as_integer().filter(|s| *s > 0).ok_or_else(|| format!("step {n}: `wait` isn't whole seconds"))?;
            continue;
        }
        let value = value.as_str().ok_or_else(|| format!("step {n}: `{kind}` isn't a string"))?;
        match kind.as_str() {
            "send" => {}
            "expect" if snapshots.iter().filter(|s| *s == value).count() == 1 => {}
            "expect" => return Err(format!("step {n}: `{value}` names no single snapshot")),
            "press" if Data::parse(value).is_ok() => {}
            "press" => return Err(format!("step {n}: `{value}` isn't `<area>:<action>`")),
            _ => return Err(format!("step {n}: unknown kind `{kind}`")),
        }
    }
    Ok(())
}

fn files(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            files(&path, extension, out)?;
        } else if path.extension().is_some_and(|e| e == extension) {
            out.push(path);
        }
    }
    Ok(())
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

#[test]
fn every_scenario_is_well_formed() {
    let krate = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut snaps = Vec::new();
    for dir in ["src", "tests"] {
        files(&krate.join(dir), "snap", &mut snaps).unwrap();
    }
    let snapshots: Vec<String> =
        snaps.iter().map(|p| stem(p).rsplit("__").next().unwrap_or_default().to_owned()).collect();
    let mut scenarios = Vec::new();
    files(&krate.join("../../tests/scenarios"), "toml", &mut scenarios).unwrap();
    for path in scenarios {
        let source = fs::read_to_string(&path).unwrap();
        if let Err(e) = check(&stem(&path), &source, &snapshots) {
            panic!("{}: {e}", path.display());
        }
    }
}

#[test]
fn a_bad_scenario_is_refused() {
    let snapshots = ["status".to_owned(), "cancelled".to_owned()];
    let good = "name = \"status-cancel\"\nconfig = \"STATUS_LIMIT = 1\"\n[[step]]\nsend = \"/leech x\"\n\
                [[step]]\nwait = 90\n[[step]]\nexpect = \"status\"\n[[step]]\npress = \"task:cancel\"\n\
                [[step]]\nexpect = \"cancelled\"";
    assert_eq!(check("status-cancel", good, &snapshots), Ok(()));
    let bad = [
        ("status-cancel", good.replace("expect = \"status\"", "expect = \"nope\"")),
        ("status-cancel", good.replace("task:cancel", "cancel")),
        ("status-cancel", good.replace("task:cancel", "task:")),
        ("status-cancel", good.replace("task:cancel", "Task:cancel")),
        ("status-cancel", good.replace("send = \"/leech x\"", "send = \"/leech x\"\npress = \"a:b\"")),
        ("status-cancel", good.replace("send", "type")),
        ("status-other", good.to_owned()),
        ("cancel", good.replace("status-cancel", "cancel")),
        ("status-cancel", "name = \"status-cancel\"".to_owned()),
        ("status-cancel", good.replace("wait = 90", "wait = 0")),
        ("status-cancel", good.replace("wait = 90", "wait = \"90s\"")),
        ("status-cancel", good.replace("\"STATUS_LIMIT = 1\"", "1")),
        ("status-cancel", good.replace("STATUS_LIMIT = 1", "STATUS_LIMIT =")),
    ];
    for (file, source) in bad {
        assert!(check(file, &source, &snapshots).is_err(), "{file}: {source}");
    }
    let ambiguous = ["status".to_owned(), "status".to_owned(), "cancelled".to_owned()];
    assert!(check("status-cancel", good, &ambiguous).is_err());
}
