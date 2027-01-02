//! Checks that `config_sample.toml`, generated from the declared settings, lists every key and has not drifted;
//! `RMLX_BLESS=1` regenerates it.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use rmlx_engine::config::i18n::{I18n, I18nError};
use rmlx_engine::config::settings::Config;
use rmlx_store::{Sqlite, Store};
use rmlx_types::{Kind, OptionValue, PyShape, Sensitivity, SettingSpec, Settings, settings};

const PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config_sample.toml");

const HEADER: &str = "\
# RMLX config.toml, with every setting and its default. Generated from the settings the code declares, so the keys
# and descriptions match docs/config.md. Copy this file to config.toml in the folder rmlx runs from and uncomment
# what you need; nothing here is active as shipped.
#
# An environment variable of the same name wins over this file. A list is an array here and separated by spaces in
# the environment. An empty string counts as unset.
#
# The first group is `locked`: read only from this file or the environment, never changed at runtime or from the
# database. A value set there by a database entry or a chat command is ignored. Leave ALLOW_PRIVATE_URLS and
# ENABLE_SHELL off unless you know why you need them.
#
# Secrets are shown as <PLACEHOLDERS>. Keep config.toml out of version control and out of backups you share. The
# bot reads it at start; secrets set later from the chat are stored in the database instead.
#
# MASTER_KEY is 64 hex characters (32 bytes), for example from `openssl rand -hex 32`. When set, the secrets and
# files RMLX stores in MongoDB are encrypted with it (AES-256-GCM). It does not encrypt the local data/cache.db:
# that file holds every setting and stored file in clear and is protected only by its owner-only folder, so
# anyone who can read data/ can read your secrets. Without DATABASE_URL, cache.db is all there is. Keep the key
# out of the database and out of this folder's backups; losing it loses the sealed data.
";

const FOOTER: &str = "
# Where rmlx finds the tools it runs, for Windows and macOS (in Docker they are in the image). Each is a binary or a
# folder holding a tool.toml. A tool not listed here is looked for in a tools folder beside rmlx, then on PATH, then
# where winget and 7-Zip install on Windows; name one only to choose it over those.
# [tools]
# ffmpeg = \"C:/tools/ffmpeg/bin/ffmpeg.exe\"
# ffprobe = \"C:/tools/ffmpeg/bin/ffprobe.exe\"
# aria2c = \"C:/tools/aria2/aria2c.exe\"
# yt-dlp = \"C:/tools/yt-dlp.exe\"
# rclone = \"C:/tools/rclone.exe\"
# 7z = \"C:/Program Files/7-Zip/7z.exe\"
# hatchzip = \"C:/tools/hatchzip.exe\"
";

fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn render(value: &OptionValue) -> String {
    match value {
        OptionValue::Bool(b) => b.to_string(),
        OptionValue::Int(n) => n.to_string(),
        OptionValue::Float(n) => format!("{n:?}"),
        OptionValue::Str(s) => quote(s),
        OptionValue::List(items) => format!("[{}]", items.iter().map(render).collect::<Vec<_>>().join(", ")),
    }
}

fn example(spec: &SettingSpec) -> String {
    match spec.key.as_str() {
        "OWNER_ID" => return "123456789".into(),
        "PORT" => return "8080".into(),
        _ => {}
    }
    if let Kind::Python(shape) = &spec.kind {
        return quote(if matches!(shape, PyShape::Servers) { "[]" } else { "{}" });
    }
    if let Some(value) = spec.default.as_ref().filter(|_| !spec.secret) {
        return render(value);
    }
    if spec.secret {
        return quote(&format!("<{}>", spec.key));
    }
    match &spec.kind {
        Kind::Bool => "false".into(),
        Kind::Int { min, .. } => min.unwrap_or(0).to_string(),
        Kind::Float { min, .. } => format!("{:?}", min.unwrap_or(0.0)),
        Kind::Str { choices } => quote(choices.first().map_or("", String::as_str)),
        Kind::List(_) | Kind::Pairs => "[]".into(),
        Kind::Python(_) | Kind::Any => quote(""),
    }
}

fn wrap(out: &mut String, text: &str) {
    let mut line = String::from("#");
    for word in text.split_whitespace() {
        if line.len() + word.len() > 110 {
            out.push_str(&line);
            out.push('\n');
            line = String::from("#");
        }
        line.push(' ');
        line.push_str(word);
    }
    out.push_str(&line);
    out.push('\n');
}

fn sample(specs: &[SettingSpec], i18n: &I18n) -> Result<String, I18nError> {
    let mut out = HEADER.to_owned();
    for (locked, title) in [(true, "Locked keys: this file or the environment only"), (false, "Settings")] {
        let _ = writeln!(out, "\n# ---- {title} ----");
        for spec in specs.iter().filter(|s| (s.sensitivity == Sensitivity::Locked) == locked) {
            out.push('\n');
            wrap(&mut out, &i18n.text("en", &spec.description, &[])?);
            let _ = writeln!(out, "# {} = {}", spec.key, example(spec));
        }
    }
    out.push_str(FOOTER);
    Ok(out)
}

#[test]
fn config_sample_is_up_to_date() {
    let generated = sample(&settings(), &I18n::embedded().unwrap()).unwrap();
    if std::env::var_os("RMLX_BLESS").is_some() {
        std::fs::write(PATH, &generated).unwrap();
        return;
    }
    assert!(
        generated == include_str!("../../../config_sample.toml"),
        "config_sample.toml is stale: run `RMLX_BLESS=1 cargo nextest run -p rmlx-engine --test config_sample`"
    );
}

#[tokio::test]
async fn config_sample_lists_every_key_and_loads() {
    let specs = settings();
    let text = include_str!("../../../config_sample.toml");
    let live: String = text
        .lines()
        .map(|line| match line.strip_prefix("# ") {
            Some(rest) if specs.iter().any(|s| rest.starts_with(&format!("{} = ", s.key))) => rest,
            _ => line,
        })
        .map(|line| format!("{line}\n"))
        .collect();
    let table: toml::Table = live.parse().unwrap();
    for spec in &specs {
        assert!(table.contains_key(&spec.key), "{} is missing from config_sample.toml", spec.key);
    }
    assert!(table.get("tools").is_none(), "the [tools] block stays commented out");
    let dir = tempfile::tempdir().unwrap();
    let store: Arc<dyn Store> = Arc::new(Sqlite::open(dir.path().join("cache.db")).await.unwrap());
    let config = Config::load(store, specs, &live, &HashMap::new()).await.unwrap();
    for key in ["ALLOW_PRIVATE_URLS", "ENABLE_SHELL"] {
        assert_eq!(config.get(key), Some(OptionValue::Bool(false)), "{key}");
    }
}
