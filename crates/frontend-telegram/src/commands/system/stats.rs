//! `/stats` from the sampler's last sample. `home`: the first page, with the tasks and speeds of now; `bot`, `system`,
//! `limits`, `repo`, `packages`, `processes`: the other pages; `gauge`, `amounts`, `cores`: their values; `page`: one
//! of them with its buttons; `may_see_system`: permission probe that records no audit refusal; `stats`,
//! `stats_press`: command and buttons; `kill`: stops a process, owner only.

use std::collections::BTreeMap;
use std::sync::Arc;

use rmlx_engine::core::FrontendOp;
use rmlx_engine::core::tasks::TaskInfo;
use rmlx_engine::stats::{Cpus, KillError, Proc, Sample};
use rmlx_types::{Actor, ChatRef, OptionValue, Role, Settings, State};

use super::BUILD;
use crate::dispatch::callback::Menu;
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::ui::banner;
use crate::ui::card::facts;
use crate::ui::format::{bar, decimal, program, share, size, time};
use crate::ui::menu::{MENU_LIFE, button, close, close_button, grid};
use crate::ui::render::{Rendered, Tr};

fn t(tr: &Tr, key: &str) -> String {
    tr.get(&format!("stats.{key}"), &[])
}

fn gauge(percent: f64) -> String {
    format!("{} {}%", bar(percent), decimal(percent, 1))
}

fn amounts(tr: &Tr, used: u64, total: u64) -> String {
    let of = tr.get("stats.of", &[("used", &size(used)), ("total", &size(total))]);
    facts([of, tr.get("stats.free", &[("size", &size(total.saturating_sub(used)))])])
}

fn cores(tr: &Tr, cpus: &Cpus) -> [(String, String); 3] {
    let count = |key: &str, n: usize| tr.get(&format!("stats.{key}"), &[("count", &n.to_string())]);
    let physical = cpus.physical.map(|p| [count("p_cores", p), count("v_cores", cpus.logical.saturating_sub(p))]);
    let total = facts(std::iter::once(cpus.logical.to_string()).chain(physical.into_iter().flatten()));
    [
        (t(tr, "total_cores"), total),
        (t(tr, "instance_cores"), cpus.instance.to_string()),
        (t(tr, "usable_cpus"), cpus.usable.to_string()),
    ]
}

async fn may_see_system(ctx: &Ctx, actor: &Actor, chat: ChatRef) -> bool {
    ctx.core.has_role(actor, Some(chat), Role::Sudo).await
}

async fn home(ctx: &Ctx, tr: &Tr, actor: &Actor, chat: ChatRef) -> Result<Rendered, HandlerError> {
    let (s, tasks) = (ctx.stats.latest(), ctx.core.list(actor, Some(chat), true).await?);
    let up = |task: &TaskInfo| match (task.state, &task.progress.detail.torrent) {
        (State::Uploading, _) => task.progress.speed,
        (State::Seeding, Some(torrent)) => torrent.upload_speed,
        _ => 0,
    };
    let down = tasks.iter().filter(|task| task.state == State::Downloading).map(|task| task.progress.speed);
    let speeds = [format!("↓ {}/s", size(down.sum())), format!("↑ {}/s", size(tasks.iter().map(up).sum()))];
    let of = [("used", &*size(s.disk_free)), ("total", &size(s.disk_total))];
    let r =
        Rendered::title(t(tr, "home")).about(tr.get("stats.running", &[("time", &time(s.uptime.as_secs()))])).fields([
            (t(tr, "tasks"), tasks.len().to_string()),
            (t(tr, "speed"), facts(speeds)),
            (t(tr, "disk_free"), tr.get("stats.of", &of)),
            (t(tr, "cpu"), gauge(f64::from(s.cpu))),
            (t(tr, "ram"), gauge(share(s.ram_used, s.ram_total))),
            (t(tr, "disk"), gauge(share(s.disk_total.saturating_sub(s.disk_free), s.disk_total))),
        ]);
    let system = may_see_system(ctx, actor, chat).await;
    let pages: &[&str] =
        if system { &["stbot", "stsys", "tlimits", "systasks", "stpkgs", "strepo"] } else { &["stbot"] };
    let buttons = pages.iter().filter_map(|p| button(t(tr, &format!("{p}.button")), "stats", p, "")).collect();
    Ok(grid(r, buttons, 2).row(close_button(tr, "stats")))
}

fn bot(tr: &Tr, s: &Sample) -> Rendered {
    let disk =
        s.disk_io.into_iter().flat_map(|io| [(t(tr, "disk_read"), size(io.0)), (t(tr, "disk_write"), size(io.1))]);
    let swap = (s.swap_total > 0).then(|| (t(tr, "swap"), amounts(tr, s.swap_used, s.swap_total)));
    let ram = [(t(tr, "ram"), amounts(tr, s.ram_used, s.ram_total))].into_iter().chain(swap);
    let more = [
        (t(tr, "disk"), amounts(tr, s.disk_total.saturating_sub(s.disk_free), s.disk_total)),
        (t(tr, "this_bot"), tr.get("stats.bot_ram", &[("size", &size(s.rss))])),
    ];
    Rendered::title(t(tr, "stbot.title")).fields(ram.chain(more).chain(disk).chain(cores(tr, &s.cpus)))
}

fn thousands(n: u64) -> String {
    if n < 1000 { n.to_string() } else { format!("{}k", n / 1000) }
}

fn system(tr: &Tr, s: &Sample, sealed: bool) -> Rendered {
    let (cpu, c) = (f64::from(s.cpu), &s.cpus);
    let freq = (c.mhz > 0).then(|| (t(tr, "cpu_freq"), format!("{:.2} GHz", c.mhz as f64 / 1000.0)));
    let load = c.load.map(|load| {
        let [one, five, fifteen] = load.map(|x| decimal(x / c.logical.max(1) as f64 * 100.0, 2));
        (t(tr, "avg_load"), tr.get("stats.load", &[("one", &one), ("five", &five), ("fifteen", &fifteen)]))
    });
    let packets = facts([format!("↓ {}", thousands(s.packets_received)), format!("↑ {}", thousands(s.packets_sent))]);
    let r = Rendered::title(t(tr, "stsys.title")).about(format!("{} {}", BUILD[0], BUILD[1])).fields(
        [
            (t(tr, "os_uptime"), time(s.system_uptime.as_secs())),
            (t(tr, "cpu"), gauge(cpu)),
            (t(tr, "traffic"), facts([format!("↓ {}", size(s.net_received)), format!("↑ {}", size(s.net_sent))])),
        ]
        .into_iter()
        .chain(freq)
        .chain(load)
        .chain([(t(tr, "total_io"), size(s.net_sent + s.net_received)), (t(tr, "packets"), packets)])
        .chain(cores(tr, c)),
    );
    if sealed { r } else { r.remark(t(tr, "unsealed")) }
}

fn limit(tr: &Tr, config: &dyn Settings, key: &str, unit: &str) -> String {
    match config.get(key) {
        Some(OptionValue::Float(v)) if v > 0.0 => format!("{v}{unit}"),
        Some(OptionValue::Int(v)) if v > 0 => format!("{v}{unit}"),
        _ => t(tr, "limit.none"),
    }
}

fn limits(tr: &Tr, config: &dyn Settings) -> Rendered {
    const SIZES: [&str; 13] = [
        "DIRECT", "TORRENT", "GD_DL", "YTDLP", "MEGA", "CLONE", "LEECH", "RC_DL", "JD", "NZB", "SEEDR", "ARCHIVE",
        "EXTRACT",
    ];
    let duration = |key: &str| match config.get(key) {
        Some(OptionValue::Int(v)) if v > 0 => time(v.unsigned_abs()),
        _ => t(tr, "limit.off"),
    };
    let label = |key: &str| t(tr, &format!("limit.{key}"));
    Rendered::title(t(tr, "tlimits.title"))
        .fields([
            (label("user_max_tasks"), limit(tr, config, "USER_MAX_TASKS", "")),
            (label("bot_max_tasks"), limit(tr, config, "BOT_MAX_TASKS", "")),
            (label("user_time"), duration("USER_TIME_INTERVAL")),
            (label("daily_tasks"), limit(tr, config, "DAILY_TASK_LIMIT", "")),
            (label("daily_mirror"), limit(tr, config, "DAILY_MIRROR_LIMIT", " GB")),
            (label("daily_leech"), limit(tr, config, "DAILY_LEECH_LIMIT", " GB")),
            (label("token_validity"), duration("VERIFY_TIMEOUT")),
            (label("playlist"), limit(tr, config, "PLAYLIST_LIMIT", "")),
            (label("storage"), limit(tr, config, "STORAGE_LIMIT", " GB")),
        ])
        .plain("\n\n")
        .bold(label("sizes"))
        .fields(SIZES.map(|key| (label(&key.to_lowercase()), limit(tr, config, &format!("{key}_LIMIT"), " GB"))))
}

fn repo(tr: &Tr) -> Rendered {
    let commit = (!BUILD[3].is_empty()).then(|| (t(tr, "commit"), BUILD[3].to_owned()));
    let system = (t(tr, "stsys.title"), format!("{} {}", BUILD[0], BUILD[1]));
    Rendered::title(t(tr, "strepo.title")).about(BUILD[2]).fields([system].into_iter().chain(commit))
}

fn packages(tr: &Tr, versions: &[(&str, String)], missing: &BTreeMap<String, Vec<String>>) -> Rendered {
    let off = |name: &str| {
        let id = if name == rmlx_tools::versions::MEGA {
            "mega".into()
        } else {
            name.to_lowercase().replace(['-', '+'], "")
        };
        missing.contains_key(&id)
    };
    let known = versions.iter().filter(|(name, v)| v != "N/A" || !off(name));
    let version = |v: &String| match v.as_str() {
        "N/A" => t(tr, "not_installed"),
        "" => t(tr, "installed"),
        _ => v.clone(),
    };
    let r = Rendered::title(t(tr, "stpkgs.title")).fields(known.map(|(name, v)| (*name, version(v))));
    if missing.is_empty() {
        return r;
    }
    r.plain("\n\n").bold(t(tr, "switched_off")).fields(missing.iter().map(|(provider, tools)| {
        let why = match &tools[..] {
            [] => t(tr, "not_built"),
            _ => tr.get("stats.lacks", &[("tools", &tools.join(", "))]),
        };
        (program(provider), why)
    }))
}

fn processes(tr: &Tr, top: &[Proc]) -> Rendered {
    let title = Rendered::title(t(tr, "systasks.title"));
    if top.is_empty() {
        return title.note(t(tr, "no_tasks"));
    }
    title.note(t(tr, "kill_hint")).fields(top.iter().enumerate().map(|(i, p)| {
        let name: String = p.name.chars().take(16).collect();
        let (cpu, ram) = (format!("{:.1}", p.cpu), format!("{:.1}", p.mem));
        let usage = tr.get("stats.usage", &[("cpu", &cpu), ("ram", &ram), ("pid", &p.pid.to_string())]);
        ((i + 1).to_string(), Rendered::new().code(name).plain("  ").plain(usage))
    }))
}

fn page(ctx: &Ctx, tr: &Tr, key: &str) -> Option<Rendered> {
    let s = ctx.stats.latest();
    let r = match key {
        "stbot" => bot(tr, &s),
        "stsys" => {
            system(tr, &s, matches!(ctx.config.get("MASTER_KEY"), Some(OptionValue::Str(k)) if !k.trim().is_empty()))
        }
        "tlimits" => limits(tr, &*ctx.config),
        "strepo" => repo(tr),
        "stpkgs" => packages(tr, &rmlx_tools::versions::all(), ctx.stats.missing()),
        "systasks" => {
            let refresh = button(t(tr, "refresh"), "stats", "systasks", "");
            let kills = s
                .top
                .iter()
                .enumerate()
                .filter_map(|(i, p)| button((i + 1).to_string(), "stats", "killproc", &p.pid.to_string()))
                .collect();
            grid(processes(tr, &s.top).row(refresh), kills, 8)
        }
        _ => return None,
    };
    let back = button(tr.get("menu.back", &[]), "stats", "home", "");
    Some(r.row(back.into_iter().chain(close_button(tr, "stats"))))
}

pub fn stats(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let at = call.message.at;
        let home = home(&ctx, &call.tr, &call.actor, at.chat).await?;
        let sent = banner::send(&ctx, at.chat, Some(at.id), &home).await?;
        let expires = ctx.clock.now() + MENU_LIFE;
        ctx.menus.open(sent.chat.chat, sent.id, Menu { area: "stats", owner: Some(call.actor.user), expires });
        Ok(())
    })
}

pub fn stats_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let (tr, at, action) = (&press.tr, press.callback.message, press.data.action());
        let role = match action {
            "home" | "stbot" | "close" => None,
            _ => Some(ctx.core.allow(&press.actor, Some(at.chat), FrontendOp::StatsSystem).await?),
        };
        if action == "killproc" {
            let answer =
                if role == Some(Role::Owner) { kill(tr, press.data.args()).await } else { t(tr, "cannot_kill") };
            ctx.transport.answer(press.callback.id, &Rendered::from(answer), true).await?;
        } else {
            ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
        }
        let rendered = match action {
            "close" => return close(&ctx, &press).await,
            "killproc" => match page(&ctx, tr, "systasks") {
                Some(page) => page,
                None => return Ok(()),
            },
            "home" => home(&ctx, tr, &press.actor, at.chat).await?,
            key => match page(&ctx, tr, key) {
                Some(page) => page,
                None => return Ok(()),
            },
        };
        ctx.transport.edit(at, &rendered).await?;
        Ok(())
    })
}

async fn kill(tr: &Tr, pid: &str) -> String {
    let Ok(pid) = pid.parse::<u32>() else { return t(tr, "no_process") };
    match rmlx_engine::stats::kill(pid).await {
        Ok(name) => tr.get("stats.killed", &[("name", &name), ("pid", &pid.to_string())]),
        Err(KillError::NotFound) => t(tr, "no_process"),
        Err(KillError::Denied) => t(tr, "kill_denied"),
    }
}

#[cfg(test)]
mod tests {
    use rmlx_engine::core::CoreError;
    use rmlx_types::Role;

    use std::collections::BTreeMap;

    use super::{bot, packages, stats, stats_press, thousands};
    use crate::client::transport::Sent;
    use crate::dispatch::handler::HandlerError;
    use crate::testing::{Harness, OWNER};
    use crate::testing::{call, press, run, sent};

    const USER: i64 = 7;

    #[tokio::test]
    async fn every_page_from_a_fixed_sample() {
        let h =
            Harness::new("DIRECT_LIMIT = 50.0\nPLAYLIST_LIMIT = 20\nUSER_TIME_INTERVAL = 30\nVERIFY_TIMEOUT = 3600")
                .await;
        stats(h.ctx.clone(), call(&h, OWNER, "stats", "").await).await.unwrap();
        let [home] = &h.fake.take()[..] else { panic!() };
        let (at, home) = sent(home);
        let at = *at;
        insta::assert_snapshot!("stats_home", home);
        for page in ["stbot", "stsys", "strepo", "stpkgs", "tlimits", "systasks"] {
            run(&h.ctx, stats_press, press(&h, OWNER, at, &format!("stats:{page}")).await.unwrap()).await;
            let [Sent::Answer { .. }, edit] = &h.fake.take()[..] else { panic!() };
            insta::assert_snapshot!(format!("stats_{page}"), sent(edit).1);
        }
        run(&h.ctx, stats_press, press(&h, OWNER, at, "stats:home").await.unwrap()).await;
        assert_eq!(sent(&h.fake.take()[1]).1, home, "Back");
    }

    #[tokio::test]
    async fn few_packets_are_shown_in_full_and_no_swap_has_no_row() {
        assert_eq!([0, 999, 1000, 4_567_890].map(thousands), ["0", "999", "1k", "4567k"]);
        let h = Harness::new("").await;
        let tr = h.ctx.tr(h.actor(OWNER).await.user).await;
        let sample = crate::testing::sample();
        assert!(bot(&tr, &sample).text().contains("Swap"));
        assert!(!bot(&tr, &rmlx_engine::stats::Sample { swap_total: 0, ..sample }).text().contains("Swap"));
    }

    #[tokio::test]
    async fn the_missing_tools_report() {
        let h = Harness::new("").await;
        let tr = h.ctx.tr(h.actor(OWNER).await.user).await;
        let missing = BTreeMap::from([
            ("aria2".to_owned(), vec!["aria2c".to_owned()]),
            ("ytdlp".to_owned(), vec!["yt-dlp".to_owned(), "ffmpeg".to_owned()]),
            ("MEGA".to_owned(), Vec::new()),
        ]);
        let versions = [("aria2", "1.37.0".to_owned()), ("yt-dlp", "N/A".to_owned())];
        insta::assert_snapshot!("stats_stpkgs_missing", packages(&tr, &versions, &missing));
    }

    #[tokio::test]
    async fn only_the_owner_may_kill_a_process() {
        let h = Harness::new("").await;
        let owner = h.actor(OWNER).await;
        h.ctx.core.add_sudo(&owner, None, h.actor(USER).await.user).await.unwrap();
        for (who, answer) in
            [(USER, "Only the bot's owner can stop a process."), (OWNER, "This process isn't running anymore.")]
        {
            stats(h.ctx.clone(), call(&h, who, "stats", "").await).await.unwrap();
            let at = *sent(&h.fake.take()[0]).0;
            run(&h.ctx, stats_press, press(&h, who, at, "stats:killproc:4000000000").await.unwrap()).await;
            let [Sent::Answer { rendered, alert: true, .. }, Sent::Edit { .. }] = &h.fake.take()[..] else { panic!() };
            assert_eq!(rendered.text(), answer);
        }
    }

    #[tokio::test]
    async fn a_user_sees_home_and_bot_pages_only() {
        let h = Harness::new("").await;
        let owner = h.actor(OWNER).await;
        h.ctx.core.authorize_user(&owner, None, h.actor(USER).await.user).await.unwrap();
        assert_eq!(
            h.ctx.core.allow(&h.actor(USER).await, None, rmlx_engine::core::FrontendOp::Stats).await.unwrap(),
            Role::User
        );
        stats(h.ctx.clone(), call(&h, USER, "stats", "").await).await.unwrap();
        let [home] = &h.fake.take()[..] else { panic!() };
        let (at, home) = sent(home);
        let at = *at;
        insta::assert_snapshot!("stats_home_user", home);
        run(&h.ctx, stats_press, press(&h, USER, at, "stats:stbot").await.unwrap()).await;
        assert_eq!(h.fake.take().len(), 2);
        for page in ["stsys", "strepo", "stpkgs", "tlimits", "systasks", "killproc"] {
            let p = press(&h, USER, at, &format!("stats:{page}")).await.unwrap();
            let refused = stats_press(h.ctx.clone(), p).await;
            assert!(matches!(refused, Err(HandlerError::Core(CoreError::Auth(_)))), "{page}: {refused:?}");
            assert!(h.fake.take().is_empty());
        }
    }
}
