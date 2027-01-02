//! `SET_COMMANDS`: registers the command list with Telegram. `run`: at start and on changes; `register`: one
//! registration; `list`: the commands, less unbuilt or switched-off ones, with the zip and unzip ones under
//! `SHOW_EXTRA_CMDS`, then the plugins' own, within Telegram's limits; `switched_off`: is a command's feature off.

use std::sync::Arc;

use rmlx_types::{OptionValue, Settings};
use tokio_util::sync::CancellationToken;
use tracing::warn;

use crate::client::transport::BotCommand;
use crate::dispatch::handler::{COMMANDS, Ctx, EXTRA};
use crate::settings::suffix;
use crate::ui::render::Tr;

const NAME: usize = 32;
const DESCRIPTION: usize = 256;
const MOST: usize = 100;

const LIST: &[&str] = &[
    "mirror",
    "qbmirror",
    "ytdl",
    "uphoster",
    "leech",
    "qbleech",
    "ytdlleech",
    "clone",
    "usetting",
    "forcestart",
    "count",
    "list",
    "search",
    "select",
    "ping",
    "status",
    "stats",
    "rss",
    "cancelall",
    "help",
    "bsetting",
    "log",
    "memory",
    "restart",
    "restartses",
];

const SWITCHES: &[(&str, &[&str])] = &[
    ("mirror", &["DISABLE_MIRROR"]),
    ("qbmirror", &["DISABLE_MIRROR", "DISABLE_TORRENTS", "DISABLE_QBIT"]),
    ("jdmirror", &["DISABLE_MIRROR", "DISABLE_JD"]),
    ("nzbmirror", &["DISABLE_MIRROR", "DISABLE_NZB"]),
    ("ytdl", &["DISABLE_MIRROR", "DISABLE_YTDLP"]),
    ("leech", &["DISABLE_LEECH"]),
    ("qbleech", &["DISABLE_LEECH", "DISABLE_TORRENTS", "DISABLE_QBIT"]),
    ("jdleech", &["DISABLE_LEECH", "DISABLE_JD"]),
    ("nzbleech", &["DISABLE_LEECH", "DISABLE_NZB"]),
    ("ytdlleech", &["DISABLE_LEECH", "DISABLE_YTDLP"]),
    ("search", &["DISABLE_SEARCH"]),
    ("count", &["DISABLE_GDRIVE"]),
    ("list", &["DISABLE_GDRIVE"]),
    ("rss", &["DISABLE_RSS"]),
    ("seedrlink", &["DISABLE_SEEDR"]),
    ("stream", &["DISABLE_STREAM"]),
    ("plugins", &["DISABLE_PLUGINS"]),
];

pub async fn run(ctx: &Arc<Ctx>, stop: &CancellationToken) {
    Box::pin(register(ctx, stop)).await;
}

async fn register(ctx: &Ctx, stop: &CancellationToken) {
    let mut changes = ctx.config.changes();
    let mut sent = None;
    loop {
        if on(&*ctx.config, "SET_COMMANDS") {
            let list = list(ctx);
            if sent.as_ref() != Some(&list) {
                match ctx.transport.set_commands(&list).await {
                    Ok(()) => sent = Some(list),
                    Err(error) => warn!(%error, "SET_COMMANDS"),
                }
            }
        }
        if !matches!(stop.run_until_cancelled(changes.changed()).await, Some(Ok(()))) {
            return;
        }
    }
}

fn on(settings: &dyn Settings, key: &str) -> bool {
    settings.get(key) == Some(OptionValue::Bool(true))
}

fn set(settings: &dyn Settings, key: &str) -> bool {
    match settings.get(key) {
        Some(OptionValue::Str(s)) => !s.is_empty(),
        Some(OptionValue::List(l)) => !l.is_empty(),
        _ => false,
    }
}

pub(crate) fn switched_off(settings: &dyn Settings, name: &str) -> bool {
    let plain = name.replace("unzip", "").replace("zip", "");
    SWITCHES.iter().any(|(n, keys)| *n == plain && keys.iter().any(|k| on(settings, k)))
}

pub(crate) fn list(ctx: &Ctx) -> Vec<BotCommand> {
    let s = &*ctx.config;
    let mut names = LIST.to_vec();
    let mut insert = |at: usize, name| names.insert(at.min(names.len()), name);
    insert(2, "jdmirror");
    insert(6, "jdleech");
    if set(s, "USENET_SERVERS") {
        insert(2, "nzbmirror");
        insert(6, "nzbleech");
    }
    insert(9, "seedrlink");
    insert(10, "stream");
    if set(s, "LOGIN_PASS") {
        insert(14, "login");
    }
    if on(s, "SHOW_EXTRA_CMDS") {
        names.extend_from_slice(EXTRA);
    }
    names.push("plugins");
    if ctx.assistant.is_some() {
        names.push(crate::commands::ai::ASK);
    }
    let tr = Tr::new(Arc::clone(&ctx.i18n), s);
    let suffix = suffix(ctx);
    names
        .into_iter()
        .filter(|name| COMMANDS.iter().any(|c| c.names[0] == *name))
        .filter(|name| !switched_off(s, name))
        .map(|name| BotCommand {
            command: if name == "login" { name.to_owned() } else { format!("{name}{suffix}") },
            description: tr.get(&format!("help.cmd.{name}"), &[]),
        })
        .chain(ctx.plugins.iter().map(|plugin| BotCommand {
            command: format!("{}{suffix}", plugin.name),
            description: match plugin.description.trim() {
                "" => plugin.name.clone(),
                about => about.chars().take(DESCRIPTION).collect(),
            },
        }))
        .filter(|command| command.command.len() <= NAME)
        .take(MOST)
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::testing::Harness;

    #[tokio::test]
    async fn a_switched_off_feature_leaves_the_list_and_every_command_carries_the_suffix() {
        let h = Harness::new("DISABLE_YTDLP = true\nCMD_SUFFIX = \"1\"\nLOGIN_PASS = \"pw\"").await;
        let names: Vec<_> = super::list(&h.ctx).into_iter().map(|c| c.command).collect();
        assert!(!names.iter().any(|n| n.starts_with("ytdl")), "{names:?}");
        assert_eq!(names[..2], ["mirror1", "qbmirror1"]);
        assert!(!names.iter().any(|n| n.contains("zip")), "{names:?}");
        let h = Harness::new("DISABLE_YTDLP = true\nSHOW_EXTRA_CMDS = true").await;
        let extra = super::list(&h.ctx).into_iter().filter(|c| c.command.contains("zip")).count();
        assert_eq!(extra, 8, "the ytdl ones go with DISABLE_YTDLP");
        assert!(names.contains(&"login".to_owned()) && names.contains(&"plugins1".to_owned()), "{names:?}");
    }

    #[tokio::test]
    async fn a_switched_off_service_takes_its_commands_with_it() {
        for (switch, gone) in [
            ("DISABLE_QBIT", ["qbmirror", "qbleech"]),
            ("DISABLE_GDRIVE", ["count", "list"]),
            ("DISABLE_LEECH", ["leech", "ytdlleech"]),
            ("DISABLE_MIRROR", ["mirror", "ytdl"]),
        ] {
            for off in [false, true] {
                let h = Harness::new(&format!("{switch} = {off}")).await;
                let names: Vec<_> = super::list(&h.ctx).into_iter().map(|c| c.command).collect();
                for name in gone {
                    assert_eq!(names.iter().any(|n| n == name), !off, "{switch} = {off}: {names:?}");
                }
            }
        }
    }
}
