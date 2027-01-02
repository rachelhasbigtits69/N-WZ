//! Setting readers for the frontend: `text_setting`, `seconds_setting` and the command `suffix`; `suffixed`: adds it to
//! each bot command a text names, and to no link, path or command that has it.

use rmlx_types::{OptionValue, Settings};

use crate::dispatch::handler::{COMMANDS, Ctx};
use crate::dispatch::router::NO_SUFFIX;

pub(crate) fn text_setting(settings: &dyn Settings, key: &str) -> Option<String> {
    match settings.get(key) {
        Some(OptionValue::Str(s)) if !s.is_empty() => Some(s),
        _ => None,
    }
}

pub(crate) fn seconds_setting(settings: &dyn Settings, key: &str) -> u64 {
    match settings.get(key) {
        Some(OptionValue::Int(n)) => n.max(0).unsigned_abs(),
        _ => 0,
    }
}

pub(crate) fn suffix(ctx: &Ctx) -> String {
    match ctx.config.get("CMD_SUFFIX") {
        Some(OptionValue::Str(suffix)) => suffix,
        _ => String::new(),
    }
}

pub(crate) fn suffixed(text: &str, suffix: &str) -> String {
    let command = |name: &str| !NO_SUFFIX.contains(&name) && COMMANDS.iter().any(|c| c.names[0] == name);
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(slash) = rest.find('/') {
        let (before, after) = rest.split_at(slash + 1);
        let first = before[..slash].chars().next_back().or_else(|| out.chars().next_back());
        let first = first.is_none_or(|c| c.is_whitespace() || c == '(');
        let end = after.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(after.len());
        let (name, tail) = after.split_at(end);
        out.push_str(before);
        out.push_str(name);
        if first && !tail.starts_with('/') && command(name) {
            out.push_str(suffix);
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::suffixed;

    #[test]
    fn only_a_command_without_the_suffix_gets_it() {
        for (text, shown) in [
            ("Add it in /usetting, Clone.", "Add it in /usetting1, Clone."),
            ("/restart update (/help)\n/rss", "/restart1 update (/help1)\n/rss1"),
            ("See /status1 and /login password", "See /status1 and /login password"),
            ("https://x/plugins data/plugins/ /v1/list /list/a", "https://x/plugins data/plugins/ /v1/list /list/a"),
            ("tea/ /s turns tea into a space, a/rss", "tea/ /s turns tea into a space, a/rss"),
        ] {
            assert_eq!(suffixed(text, "1"), shown);
        }
    }
}
