//! `/help`: a tour of what the bot can do. `menu`: the main commands and the topics; `topic`: one topic's commands; `visible`: those that are
//! switched on; `plugin_row`: a plugin command's row; `help`: the command; `guide_press`: topic buttons, the owner's
//! topic for sudo users only; `help_press`: those and the command pages of `ui::usage`.

use std::sync::Arc;

use rmlx_types::{CommandSpec, Role};

use crate::dispatch::handler::{COMMANDS, Call, Command, Ctx, EXTRA, Handled, HandlerError, Press};
use crate::settings::suffix;
use crate::ui::commands::switched_off;
use crate::ui::menu::{button, close, close_button, grid, run_button, send_menu};
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};
use crate::ui::unfinished::on;
use crate::ui::usage;

type Sections = &'static [(&'static str, &'static [&'static str])];

const TOPICS: [(&str, Sections); 11] = [
    (
        "telegram",
        &[(
            "",
            &[
                "leech",
                "qbleech",
                "ytdlleech",
                "jdleech",
                "nzbleech",
                "zipleech",
                "unzipleech",
                "qbzipleech",
                "qbunzipleech",
                "ytdlzipleech",
            ],
        )],
    ),
    (
        "cloud",
        &[(
            "",
            &[
                "mirror",
                "qbmirror",
                "ytdl",
                "jdmirror",
                "nzbmirror",
                "uphoster",
                "category",
                "zipmirror",
                "unzipmirror",
                "qbzipmirror",
                "qbunzipmirror",
            ],
        )],
    ),
    ("videos", &[("", &["ytdl", "ytdlleech", "ytdlzip"])]),
    ("torrents", &[("", &["qbleech", "qbmirror", "select", "search", "seedrlink"])]),
    ("copy", &[("", &["clone", "count", "list"])]),
    ("find", &[("", &["search", "list"])]),
    ("watch", &[("", &["stream"])]),
    ("feeds", &[("", &["rss"])]),
    ("tasks", &[("", &["status", "cancel", "forcestart"])]),
    ("account", &[("", &["usetting", "weblogin", "login", "stats", "ping", "ask", "help"])]),
    (
        "admin",
        &[
            (
                "people",
                &["users", "authorize", "unauthorize", "addsudo", "rmsudo", "blacklist", "rmblacklist", "broadcast"],
            ),
            (
                "bot",
                &["bsetting", "plugins", "restart", "restartses", "log", "memory", "audit", "shell", "exportsession"],
            ),
            ("files", &["cancelall", "del", "gdclean", "addimage", "images"]),
        ],
    ),
];

const HOME: Sections = &[("", &["leech", "mirror", "ytdlleech", "clone", "status", "usetting", "stats"])];
const PLUGINS: &str = "plugins";

fn visible(ctx: &Ctx, sections: Sections) -> impl Iterator<Item = (&'static str, Vec<&'static Command>)> {
    let shown = |name: &str| {
        (ctx.assistant.is_some() || name != crate::commands::ai::ASK)
            && (on(ctx, "SHOW_EXTRA_CMDS") || !EXTRA.contains(&name))
            && !switched_off(&*ctx.config, name)
    };
    sections.iter().map(move |(section, names)| {
        let commands = names.iter().filter(|n| shown(n)).filter_map(|n| COMMANDS.iter().find(|c| c.names[0] == *n));
        (*section, commands.collect())
    })
}

fn with_role(ctx: &Ctx, admin: bool) -> impl Iterator<Item = &CommandSpec> {
    ctx.plugins.iter().filter(move |plugin| (plugin.role == Role::User) != admin)
}

fn menu(ctx: &Ctx, tr: &Tr, sudo: bool) -> Rendered {
    let useful = |sections| visible(ctx, sections).any(|(_, commands)| !commands.is_empty());
    let known = TOPICS.iter().filter(|(topic, sections)| (sudo || *topic != "admin") && useful(sections));
    let known = known.map(|(topic, _)| *topic);
    let plugins = with_role(ctx, false).next().map(|_| PLUGINS);
    let buttons = known.chain(plugins).filter_map(|topic| {
        let button = button(tr.get(&format!("help.topic.{topic}.button"), &[]), "help", "guide", topic)?;
        let main = matches!(topic, "telegram" | "cloud");
        Some(if main { button.styled(ButtonStyle::Primary) } else { button })
    });
    let suffix = suffix(ctx);
    let shown = visible(ctx, HOME).flat_map(|(_, commands)| commands);
    let rows = shown.map(|c| (format!("/{}{suffix}", c.names[0]), tr.get(&format!("help.cmd.{}", c.names[0]), &[])));
    let r = Rendered::title(tr.get("help.title", &[])).fields(rows);
    grid(r, buttons.collect(), 2).row(close_button(tr, "help"))
}

fn plugin_row(plugin: &CommandSpec, suffix: &str) -> (String, String) {
    let args = plugin.usage.trim().split_once(' ').map(|(_, args)| format!(" {args}")).unwrap_or_default();
    (format!("/{}{suffix}{args}", plugin.name), plugin.description.clone())
}

fn topic(ctx: &Ctx, tr: &Tr, name: &str) -> Option<Rendered> {
    let suffix = suffix(ctx);
    let typed = |name: &str| match name {
        "login" => format!("/{name}"),
        _ => format!("/{name}{suffix}"),
    };
    let sections = TOPICS.iter().find(|(topic, _)| *topic == name).map(|(_, sections)| *sections);
    if sections.is_none() && name != PLUGINS {
        return None;
    }
    let say = |part: &str| tr.get(&format!("help.topic.{name}.{part}"), &[]);
    let mut r = Rendered::title(tr.get("help.title", &[])).about(say("button"));
    let mut short = Vec::new();
    for (section, commands) in sections.into_iter().flat_map(|sections| visible(ctx, sections)) {
        let rows = commands.iter().map(|c| (typed(c.names[0]), tr.get(&format!("help.cmd.{}", c.names[0]), &[])));
        r = match section {
            "" => r.fields(rows),
            section => r.headed(&tr.get(&format!("help.section.{section}"), &[]), rows),
        };
        let plain = |alias: &str| matches!(alias, "restartall" | "statusall");
        short.extend(commands.iter().flat_map(|c| {
            c.names[1..].iter().map(|a| (if plain(a) { format!("/{a}") } else { typed(a) }, typed(c.names[0])))
        }));
    }
    if matches!(name, PLUGINS | "admin") {
        r = r.fields(with_role(ctx, name == "admin").map(|plugin| plugin_row(plugin, &suffix)));
    }
    r = r.headed(&tr.get("help.short", &[]), short);
    let how = |command: &str| button(tr.get("help.how", &[("cmd", &typed(command))]), "help", "use", command);
    let main = match name {
        "telegram" => how("leech"),
        "cloud" => how("mirror"),
        "videos" => how("ytdl"),
        "copy" => how("clone"),
        "tasks" => run_button(tr.get("help.open.status", &[]), "status"),
        "account" => run_button(tr.get("help.open.usetting", &[]), "usetting"),
        "feeds" => run_button(tr.get("help.open.rss", &[]), "rss"),
        _ => None,
    };
    if let Some(main) = main {
        r = r.row([main.styled(ButtonStyle::Primary)]);
    }
    let back: Option<Button> = button(tr.get("menu.back", &[]), "help", "guide", "home");
    Some(r.row(back.into_iter().chain(close_button(tr, "help"))))
}

pub fn help(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let sudo = ctx.core.has_role(&call.actor, Some(call.message.at.chat), Role::Sudo).await;
        send_menu(&ctx, &call, "help", Some(call.actor.user), &menu(&ctx, &call.tr, sudo)).await?;
        Ok(())
    })
}

async fn guide_press(ctx: &Ctx, press: &Press) -> Result<(), HandlerError> {
    let (tr, at, name) = (&press.tr, press.callback.message, press.data.args());
    let sudo = ctx.core.has_role(&press.actor, Some(at.chat), Role::Sudo).await;
    if name == "admin" && !sudo {
        ctx.transport.answer(press.callback.id, &Rendered::from(tr.get("help.not_sudo", &[])), true).await?;
        return Ok(());
    }
    ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
    let rendered = if name == "home" { Some(menu(ctx, tr, sudo)) } else { topic(ctx, tr, name) };
    if let Some(rendered) = rendered {
        ctx.transport.edit(at, &rendered).await?;
    }
    Ok(())
}

pub fn help_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        if press.data.action() == "guide" {
            return guide_press(&ctx, &press).await;
        }
        ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
        if press.data.action() == "close" {
            return close(&ctx, &press).await;
        }
        if let Some(page) = usage::open(&press.tr, &suffix(&ctx), press.data.action(), press.data.args()) {
            ctx.transport.edit(press.callback.message, &page).await?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;

    use rmlx_types::{CommandSpec, Role};

    use super::{TOPICS, help, help_press};
    use crate::client::transport::Sent;
    use crate::dispatch::handler::COMMANDS;
    use crate::testing::{Harness, OWNER, call, flat, press, run, sent};
    use crate::ui::render::Action;
    use crate::ui::usage::{Usage, send_usage};

    #[test]
    fn every_command_is_in_a_topic() {
        let listed: Vec<_> = TOPICS.iter().flat_map(|(_, s)| s.iter()).flat_map(|(_, names)| names.iter()).collect();
        for command in COMMANDS.iter().filter(|c| !matches!(c.names[0], "start" | "lockmysession")) {
            assert!(listed.contains(&&command.names[0]), "{}", command.names[0]);
        }
    }

    #[tokio::test]
    async fn help_shows_every_topic_with_its_commands_and_suffix() {
        let h = Harness::new("CMD_SUFFIX = \"1\"").await;
        help(h.ctx.clone(), call(&h, OWNER, "help", "").await).await.unwrap();
        let [home] = &h.fake.take()[..] else { panic!() };
        let (at, home) = sent(home);
        let at = *at;
        insta::assert_snapshot!("system_help", home);
        let mut pages = String::new();
        for (name, _) in TOPICS {
            run(&h.ctx, help_press, press(&h, OWNER, at, &format!("help:guide:{name}")).await.unwrap()).await;
            write!(pages, "\n=== {name}\n{}", sent(&h.fake.take()[1]).1).unwrap();
        }
        insta::assert_snapshot!("system_help_pages", pages);
        run(&h.ctx, help_press, press(&h, OWNER, at, "help:guide:home").await.unwrap()).await;
        assert_eq!(sent(&h.fake.take()[1]).1, home, "Back");
    }

    #[tokio::test]
    async fn a_plugins_command_is_on_its_page_and_in_telegrams_menu() {
        let mut h = Harness::new("CMD_SUFFIX = \"1\"").await;
        let spec = |name: &str, role| CommandSpec {
            name: name.into(),
            aliases: vec![format!("{name}x")],
            role,
            pending: None,
            needs_input: true,
            attachment: None,
            ai: false,
            description: "Shows the <weather>".into(),
            usage: format!("/{name} <city>"),
        };
        std::sync::Arc::get_mut(&mut h.ctx).unwrap().plugins =
            vec![spec("weather", Role::User), spec("own", Role::Owner)];
        let tr = h.ctx.tr(rmlx_types::UserId(7)).await;
        let page = |name: &str| flat(&super::topic(&h.ctx, &tr, name).unwrap().text());
        let line = |name: &str| format!("/{name}1 <city> Shows the <weather>");
        assert!(
            page("plugins").contains(&line("weather")) && !page("plugins").contains("/own1"),
            "{}",
            page("plugins")
        );
        assert!(page("admin").contains(&line("own")), "{}", page("admin"));
        let menu = crate::ui::commands::list(&h.ctx);
        assert!(menu.iter().any(|c| c.command == "weather1" && c.description == "Shows the <weather>"));
    }

    #[tokio::test]
    async fn every_page_of_a_command_opens_and_leads_back_to_its_card_and_close_deletes_the_command_too() {
        let h = Harness::new("").await;
        for command in ["leech", "ytdl", "clone"] {
            let usage = Usage::of(command);
            let c = call(&h, OWNER, "mirror", "").await;
            send_usage(&h.ctx, &c.message, &c.tr, command).await.unwrap();
            let [first] = &h.fake.take()[..] else { panic!() };
            let (at, card) = sent(first);
            let at = *at;
            let mut snapshot = card.to_string();
            let groups = (0..usage.groups().len()).map(|n| format!("grp:{command}:{n}"));
            let flags = (0..usage.flags().count()).map(|n| format!("flag:{command}:{n}"));
            for data in [format!("opts:{command}")].into_iter().chain(groups).chain(flags) {
                run(&h.ctx, help_press, press(&h, 7, at, &format!("help:{data}")).await.unwrap()).await;
                let mut page = match &h.fake.take()[..] {
                    [Sent::Answer { alert: false, .. }, page] => sent(page).1.clone(),
                    other => panic!("{data}: {other:?}"),
                };
                write!(snapshot, "\n=== {data}\n{page}").unwrap();
                assert!(!page.text().contains("help."), "{data}: a text is missing\n{page}");
                assert!(page.text().encode_utf16().count() < 2000, "{data} is long");
                for _ in 0..3 {
                    let Action::Callback(back) = page.keyboard().last().unwrap()[0].action.clone() else { panic!() };
                    run(&h.ctx, help_press, press(&h, 7, at, &back.to_string()).await.unwrap()).await;
                    page = sent(&h.fake.take()[1]).1.clone();
                    if page == *card {
                        break;
                    }
                }
                assert_eq!(page, *card, "{data}: Back");
            }
            insta::assert_snapshot!(format!("system_help_{}", usage.name()), snapshot);
            run(&h.ctx, help_press, press(&h, OWNER, at, "help:close").await.unwrap()).await;
            assert_eq!(h.fake.take()[1..], [Sent::Delete(at), Sent::Delete(c.message.at)]);
            assert!(press(&h, OWNER, at, "help:close").await.is_err(), "closed");
        }
    }
}
