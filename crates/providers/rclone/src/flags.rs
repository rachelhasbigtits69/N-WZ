//! Shared rclone transfer arguments and user flags. `chosen`: `-rcf`, else `RCLONE_FLAGS`; `parse`:
//! `--key:value|--flag` into arguments, each value joined with `=` so it never becomes its own flag; `transfer`: the
//! common command.

use std::path::Path;

use rmlx_types::names::excluded_extensions;
use rmlx_types::{OptionValue, Settings};

#[must_use]
pub(crate) fn chosen(rcf: Option<&str>, settings: &dyn Settings) -> String {
    match rcf.filter(|f| !f.is_empty()) {
        Some(flags) => flags.to_owned(),
        None => match settings.get("RCLONE_FLAGS") {
            Some(OptionValue::Str(flags)) => flags,
            _ => String::new(),
        },
    }
}

#[must_use]
pub(crate) fn parse(flags: &str) -> Vec<String> {
    let piece = |flag: &str| match flag.split_once(':') {
        Some((key, value)) => format!("{}={}", key.trim(), value.trim()),
        None => flag.trim().to_owned(),
    };
    flags.split('|').filter(|f| !f.trim().is_empty()).map(piece).collect()
}

#[must_use]
pub(crate) fn transfer(method: &str, config: &Path, source: &str, dest: &str, settings: &dyn Settings) -> Vec<String> {
    let mut args = vec![method.to_owned(), "--fast-list".into(), "--config".into(), config.display().to_string()];
    let rest = ["-P", source, dest, "--retries-sleep", "3s", "--ignore-case", "--low-level-retries", "1", "-M"];
    args.extend(rest.map(str::to_owned));
    args.extend(["--exclude".to_owned(), format!("*.{{{}}}", excluded_extensions(settings).join(","))]);
    args
}

#[cfg(test)]
mod tests {
    use rmlx_types::{OptionValue, Settings};

    use super::{chosen, parse};

    struct Flags(Option<&'static str>);

    impl Settings for Flags {
        fn get(&self, key: &str) -> Option<OptionValue> {
            self.0.filter(|_| key == "RCLONE_FLAGS").map(|f| OptionValue::Str(f.into()))
        }
    }

    #[test]
    fn key_value_pieces_split_at_their_first_colon() {
        let args = parse("--buffer-size:8M| --tpslimit : 3 |--fast-list||--user-agent:a:b");
        assert_eq!(args, ["--buffer-size=8M", "--tpslimit=3", "--fast-list", "--user-agent=a:b"]);
        assert!(parse(" ").is_empty());
    }

    #[test]
    fn a_value_never_becomes_a_flag_of_its_own() {
        assert_eq!(parse("--checksum:--config=/etc/x"), ["--checksum=--config=/etc/x"]);
    }

    #[test]
    fn rcf_wins_then_the_resolved_setting() {
        assert_eq!(chosen(Some("--a"), &Flags(Some("--b"))), "--a");
        assert_eq!(chosen(None, &Flags(Some("--b"))), "--b");
        assert_eq!(chosen(Some(""), &Flags(None)), "");
    }
}
