//! Tests manifest parsing, error field names, version checks and setting coercion.

use super::*;

const IMDB: &str = r#"
name = "imdb"
version = "1.0.0"
kind = "command"
api = "0.3"
min_bot = "0.1.0"
permissions = ["net:imdb.com", "net:*.media-imdb.com", "fs:plugin-data"]

[[commands]]
name = "imdb"
aliases = ["im"]
access = "sudo"
pending = "Searching IMDB…"
attachment = { whole_up_to = 52428800, head = 5242880 }

[config_schema.template]
type = "string"
default = ""

[config_schema.results]
type = "int"
default = 10
min = 1
max = 50
"#;

fn field(text: &str) -> String {
    Manifest::parse(text).unwrap_err().field
}

#[test]
fn a_manifest_parses_and_prints_back() {
    let manifest = Manifest::parse(IMDB).unwrap();
    assert_eq!(manifest.kind, PluginKind::Command);
    assert_eq!(manifest.api, API);
    assert_eq!(manifest.platforms, ["*"]);
    assert_eq!(manifest.permissions[1], Permission::Net("*.media-imdb.com".into()));
    assert_eq!(manifest.commands[0].access, Access::Sudo);
    assert_eq!(manifest.config_schema["results"].kind, SettingKind::Integer);
    assert_eq!(Manifest::parse(&manifest.to_toml()).unwrap(), manifest);
}

#[test]
fn each_error_names_its_field() {
    let cases = [
        (IMDB.replace("\"imdb\"\nversion", "\"IMDb\"\nversion"), "name"),
        (IMDB.replace("net:imdb.com", "net:imdb.com/path"), "plugin.toml"),
        (IMDB.replace("aliases = [\"im\"]", "aliases = [\"imdb\"]"), "commands[0]"),
        (IMDB.replace("head = 5242880", "head = 0"), "commands[0].attachment"),
        (IMDB.replace("default = 10", "default = 99"), "config_schema.results.default"),
        (IMDB.replace("default = 10", "default = \"ten\""), "config_schema.results.default"),
        (IMDB.replace("kind = \"command\"", "kind = \"search\""), "commands"),
        (IMDB.replace("api = \"0.3\"", "api = \"1\""), "plugin.toml"),
        (format!("{IMDB}\nunknown = 1"), "plugin.toml"),
        (IMDB.replace("min_bot", "domains = [\"imdb.com\"]\nmin_bot"), "domains"),
    ];
    for (text, want) in cases {
        assert_eq!(field(&text), want, "{text}");
    }
    let unknown = Manifest::parse(&IMDB.replace("fs:plugin-data", "fs:home")).unwrap_err();
    assert!(unknown.message.contains("unknown permission `fs:home`"), "{unknown}");
}

#[test]
fn the_host_checks_api_and_min_bot_and_takes_ai() {
    let bot = Version::new(0, 1, 0);
    let manifest = Manifest::parse(IMDB).unwrap();
    assert_eq!(manifest.check(&bot), Ok(()));
    let newer = Manifest::parse(&IMDB.replace("api = \"0.3\"", "api = \"0.4\"")).unwrap();
    assert_eq!(newer.check(&bot).unwrap_err().field, "api");
    assert_eq!(manifest.check(&Version::new(0, 0, 9)).unwrap_err().field, "min_bot");
    let ai = Manifest::parse(&IMDB.replace("\"fs:plugin-data\"", "\"ai\"")).unwrap();
    assert_eq!(ai.check(&bot), Ok(()));
}

#[test]
fn semver_policy() {
    let api = |major, minor| Api { major, minor };
    assert!(api(0, 1).accepts(api(0, 1)));
    assert!(!api(0, 2).accepts(api(0, 1)));
    assert!(api(2, 3).accepts(api(2, 0)) && api(2, 3).accepts(api(1, 9)));
    assert!(!api(2, 3).accepts(api(2, 4)) && !api(2, 3).accepts(api(0, 1)) && !api(2, 3).accepts(api(3, 0)));
}

#[test]
fn settings_coerce_as_wzml_x() {
    let manifest = Manifest::parse(IMDB).unwrap();
    let results = &manifest.config_schema["results"];
    assert_eq!(results.coerce(" 7 "), Ok(Value::Integer(7)));
    assert_eq!(results.coerce("x"), Err("expected a whole number".into()));
    assert_eq!(results.coerce("0"), Err("must be at least 1".into()));
    assert_eq!(results.coerce("51"), Err("must be at most 50".into()));
    let flag = Setting { kind: SettingKind::Boolean, ..manifest.config_schema["template"].clone() };
    assert_eq!(flag.coerce("ON"), Ok(Value::Boolean(true)));
    assert_eq!(flag.coerce("maybe"), Err("expected true or false".into()));
    let list = Setting { kind: SettingKind::List, ..flag };
    assert_eq!(list.coerce("a, b,,c"), Ok(Value::List(vec!["a".into(), "b".into(), "c".into()])));
    let choice = Setting { kind: SettingKind::String, choices: vec![Value::Text("a".into())], ..list };
    assert_eq!(choice.coerce("b"), Err("must be one of a".into()));
}
