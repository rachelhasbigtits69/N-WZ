//! Plays every `tests/scenarios/*.toml` through the real router against snapshots, and checks that every render
//! function has a snapshot.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rmlx_types::{ChatRef, Reply, State};
use toml::{Table, Value};

use crate::client::transport::{Callback, Incoming, Message, MessageRef, Sent, User};
use crate::dispatch::router::Router;
use crate::dispatch::router::plugin::markup::plugin_reply;
use crate::testing::harness;
use crate::testing::{Harness, OWNER};
use crate::ui::render::{Action, Rendered};

const GROUP: ChatRef = ChatRef { chat: -1_001_000_000_001, thread: None };

fn krate() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn files(dir: &Path, extension: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for path in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if path.is_dir() {
            out.extend(files(&path, extension));
        } else if path.extension().is_some_and(|e| e == extension) {
            out.push(path);
        }
    }
    out
}

fn snapshots() -> HashMap<String, Option<String>> {
    let mut all = HashMap::new();
    for path in files(&krate().join("src"), "snap") {
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        let name = stem.rsplit("__").next().unwrap().to_owned();
        let source = fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
        let body = source.splitn(3, "---\n").nth(2).unwrap().trim_end().to_owned();
        all.entry(name).and_modify(|b| *b = None).or_insert(Some(body));
    }
    all
}

async fn run(source: &str, snapshots: &HashMap<String, Option<String>>) -> Result<(), String> {
    let table: Table = source.parse().map_err(|e: toml::de::Error| e.message().to_owned())?;
    let h = harness(table.get("config").and_then(Value::as_str).unwrap_or_default()).await;
    let owner = h.actor(OWNER).await;
    let me = User { id: OWNER, name: "User".into(), username: None, ..User::default() };
    let router = Router::new();
    let (mut shown, mut fresh) = (Vec::<(MessageRef, Rendered)>::new(), VecDeque::<Rendered>::new());
    let steps = table.get("step").and_then(Value::as_array).ok_or("no `[[step]]`")?;
    for (n, step) in (1..).zip(steps) {
        let (kind, value) = step.as_table().and_then(|t| t.iter().next()).ok_or(format!("step {n}: empty"))?;
        let incoming = match (kind.as_str(), value) {
            ("send", Value::String(text)) => {
                let mut message = Message::new(MessageRef { chat: GROUP, id: n }, text.as_str());
                message.sender = Some(me.clone());
                h.fake.add_message(message.clone());
                Incoming::Message(message)
            }
            ("press", Value::String(data)) => {
                let has = |r: &Rendered| {
                    r.keyboard()
                        .iter()
                        .flatten()
                        .any(|b| matches!(&b.action, Action::Callback(d) if d.to_string() == *data))
                };
                let at = shown.iter().rev().find(|(_, r)| has(r)).ok_or(format!("step {n}: no button `{data}`"))?.0;
                Incoming::Callback(Callback { id: n, from: me.clone(), message: at, data: data.clone() })
            }
            ("wait", Value::Integer(seconds)) => {
                h.clock.advance(Duration::from_secs(seconds.unsigned_abs()));
                continue;
            }
            ("expect", Value::String(name)) => {
                let want = snapshots.get(name).cloned().flatten().ok_or(format!("step {n}: no single `{name}`"))?;
                let got = fresh.pop_front().ok_or(format!("step {n}: nothing was sent"))?;
                if got.to_string().trim_end() != want {
                    return Err(format!("step {n}: sent\n{got}\nnot `{name}`:\n{want}"));
                }
                continue;
            }
            _ => return Err(format!("step {n}: unknown `{kind}`")),
        };
        fresh.clear();
        if let Some(task) = router.handle(&h.ctx, incoming).await {
            tokio::time::timeout(Duration::from_secs(10), task)
                .await
                .map_err(|_| format!("step {n}: still running"))?
                .map_err(|e| e.to_string())?;
        }
        for _ in 0..1000 {
            let tasks = h.ctx.core.list(&owner, None, true).await.map_err(|e| e.to_string())?;
            if !tasks.iter().any(|t| t.state == State::QueuedDownload) {
                break;
            }
            tokio::task::yield_now().await;
        }
        for sent in h.fake.take() {
            match sent {
                Sent::Send { at, rendered, .. } => {
                    shown.push((at, rendered.clone()));
                    fresh.push_back(rendered);
                }
                Sent::Edit { message, rendered } => {
                    shown.retain(|(at, _)| *at != message);
                    shown.push((message, rendered.clone()));
                    fresh.push_back(rendered);
                }
                Sent::Answer { rendered, .. } if !rendered.text().is_empty() => fresh.push_back(rendered),
                Sent::Delete(message) => shown.retain(|(at, _)| *at != message),
                _ => {}
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn every_scenario_plays_as_written() {
    let snapshots = snapshots();
    let mut failed = Vec::new();
    for path in files(&krate().join("../../tests/scenarios"), "toml") {
        if let Err(e) = run(&fs::read_to_string(&path).unwrap(), &snapshots).await {
            failed.push(format!("{}: {e}", path.display()));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}

#[tokio::test]
async fn a_step_that_renders_another_snapshot_fails() {
    let snapshots = snapshots();
    let good = fs::read_to_string(krate().join("../../tests/scenarios/status-pages.toml")).unwrap();
    assert_eq!(run(&good, &snapshots).await, Ok(()));
    let swapped = good.replacen("expect = \"status_pages_next\"", "expect = \"status_pages_overview\"", 1);
    assert!(run(&swapped, &snapshots).await.unwrap_err().starts_with("step "));
}

async fn said(h: &Harness, text: &str, reply: Option<&str>) -> Vec<Rendered> {
    let mut message = Message::new(MessageRef { chat: GROUP, id: 2 }, text);
    message.sender = Some(User { id: OWNER, name: "User".into(), username: None, ..User::default() });
    message.reply = reply.map(|r| Box::new(Message::new(MessageRef { chat: GROUP, id: 1 }, r)));
    Router::new().handle(&h.ctx, Incoming::Message(message)).await.unwrap().await.unwrap();
    h.fake
        .take()
        .into_iter()
        .filter_map(|s| if let Sent::Send { rendered, .. } = s { Some(rendered) } else { None })
        .collect()
}

#[tokio::test]
async fn views_left_without_a_snapshot() {
    let h = harness("").await;
    insta::assert_snapshot!("tasks_bad_flag", said(&h, "/leech https://a.b/f -sp 2xg", None).await[0]);
    insta::assert_snapshot!("tasks_bulk_empty", said(&h, "/mirror -b", None).await[0]);
    let links = "https://a.b/1\nhttps://a.b/2\nhttps://a.b/3";
    let line = said(&h, "/mirror -b -n x", Some(links)).await[0].to_string();
    let tag = h.ctx.multi.lock().unwrap().keys().next().cloned().unwrap();
    insta::assert_snapshot!("tasks_cancel_line", line.replace(&tag, "<tag>"));
    insta::assert_snapshot!("admin_authorized", said(&h, "/authorize 555", None).await[0]);
    insta::assert_snapshot!("admin_promoted", said(&h, "/addsudo 555", None).await[0]);
    insta::assert_snapshot!("admin_not_blacklisted", said(&h, "/rmblacklist 556", None).await[0]);
    let reply = Reply {
        text: "<b>Dune</b> <i>2021</i> &lt;tag&gt; <a href=\"https://imdb.com/t\">IMDb</a> <x>".into(),
        buttons: vec![vec![rmlx_types::Button { text: "Again".into(), data: "imdb:again:2".into(), url: None }]],
        ..Reply::default()
    };
    insta::assert_snapshot!("router_plugin_reply", plugin_reply("imdb", &reply, false).unwrap());
}

const VIEWS: &[(&str, &[&str])] = &[
    ("ui::card::padded", &["card"]),
    ("commands::rss::text::on", &["rss_list"]),
    ("ui::usage::title", &["system_help_mirror"]),
    ("ui::status::machine", &["status_idle"]),
    ("ui::status::sure", &["status_sure"]),
    ("ui::done::notice", &["prompt_cancelled"]),
    ("commands::ai::rendered", &["ai_reply"]),
    ("commands::admin::audit::log", &["audit_short"]),
    ("commands::admin::broadcast::delivered", &["broadcast_sent"]),
    ("commands::admin::broadcast::usage", &["broadcast_usage"]),
    ("commands::admin::broadcast::working", &["broadcast_editing"]),
    ("commands::admin::users::add_blacklist", &["admin_blacklisted", "admin_blacklisted_forever"]),
    ("commands::admin::users::auth", &["admin_authorized"]),
    ("commands::admin::users::list", &["admin_users"]),
    ("commands::admin::users::said", &["admin_authorized", "admin_not_blacklisted"]),
    ("commands::admin::users::usage", &["admin_blacklist_usage", "admin_authorize_usage"]),
    ("commands::admin::users::remove_blacklist", &["admin_unblacklisted", "admin_not_blacklisted"]),
    ("commands::admin::users::sudo", &["admin_promoted"]),
    ("commands::drive::browser::pick_page", &["gdl_page"]),
    ("commands::drive::card", &["count_usage"]),
    ("commands::drive::how", &["count_usage"]),
    ("commands::drive::clean::view::failed", &["gdclean_error"]),
    ("commands::drive::clean::view::confirm", &["gdclean_confirm"]),
    ("commands::drive::clean::view::page", &["gdclean_browser"]),
    ("commands::drive::clean::view::picker_page", &["gdclean_picker"]),
    ("commands::drive::count::result", &["count_folder"]),
    ("commands::drive::list::headed", &["list_options"]),
    ("commands::drive::list::menu", &["list_options"]),
    ("commands::plugins::after", &["plugins_installed", "plugins_rejected"]),
    ("commands::plugins::code", &["plugins_main"]),
    ("commands::images::empty", &["images_none"]),
    ("commands::plugins::dead", &["plugins_gone"]),
    ("commands::plugins::footer", &["plugins_list", "plugins_gone"]),
    ("commands::plugins::install::back", &["plugins_install"]),
    ("commands::plugins::install::card", &["plugins_card", "plugins_installed"]),
    ("commands::plugins::install::installed", &["plugins_installed"]),
    ("commands::plugins::install::pick", &["plugins_pick"]),
    ("commands::plugins::install::view", &["plugins_install"]),
    ("commands::plugins::list::list", &["plugins_list"]),
    ("commands::plugins::list::main", &["plugins_main"]),
    ("commands::plugins::list::plugin", &["plugins_view_owner", "plugins_view_sudo"]),
    ("commands::plugins::manage::confirm", &["plugins_confirm"]),
    ("commands::plugins::market::page", &["plugins_market", "plugins_rejected"]),
    ("commands::plugins::market::show_entry", &["plugins_entry"]),
    ("commands::plugins::rejected", &["plugins_rejected"]),
    ("commands::plugins::settings::view", &["plugins_settings"]),
    ("commands::plugins::view", &["plugins_list", "plugins_entry"]),
    ("commands::rss::menu::menu", &["rss_menu_sudo", "rss_menu_sudo_chat", "rss_menu_user"]),
    ("commands::rss::prompt", &["rss_prompt_sub", "rss_prompt_unsubscribe"]),
    ("commands::rss::subscribe::subscribed", &["rss_subscribed"]),
    ("commands::search::head", &["search_found"]),
    ("commands::search::menu::sites_page", &["search_first_api", "search_first_plugins", "search_sites_plugins"]),
    (
        "commands::search::menu::first",
        &[
            "search_first_api",
            "search_first_neither",
            "search_first_nokey",
            "search_first_plugins",
            "search_first_tool",
        ],
    ),
    ("commands::start::greeting", &["access_start_authorized", "access_start_unauthorized", "access_start_bot_pm"]),
    ("commands::start::login_reply", &["access_login_done", "access_login_wrong"]),
    ("commands::start::notice", &["access_login_wrong", "access_start_used"]),
    ("commands::start::token_view", &["access_start_token", "access_start_activated"]),
    ("commands::stream::usage", &["stream_usage"]),
    ("commands::stream::refused", &["stream_off", "stream_no_base", "stream_no_clients", "stream_delete_nothing"]),
    ("commands::stream::mint::blocked", &["stream_merge_refused"]),
    ("commands::stream::reply::deleted", &["stream_delete_playlist"]),
    ("commands::stream::reply::card", &["stream_one_video"]),
    ("commands::stream::reply::by", &["stream_one_video"]),
    ("commands::stream::reply::many", &["stream_first_20"]),
    ("commands::stream::reply::merged", &["stream_merge"]),
    ("commands::stream::reply::one", &["stream_one_video", "stream_one_document"]),
    ("commands::stream::reply::playlist", &["stream_playlist"]),
    ("commands::system::export::prompt", &["export_steps"]),
    ("commands::system::export::screen", &["export_steps", "export_timeout"]),
    ("commands::system::export::with_stop", &["export_steps"]),
    ("commands::system::ping::card", &["system_ping"]),
    ("commands::system::restart::confirm", &["restart_confirm", "restart_sessions_confirm"]),
    ("commands::system::restart::restarted_header", &["restart_done", "restart_other"]),
    ("commands::system::stats::bot", &["stats_stbot"]),
    ("commands::system::stats::home", &["stats_home", "stats_home_user"]),
    ("commands::system::stats::limits", &["stats_tlimits"]),
    ("commands::system::stats::packages", &["stats_stpkgs", "stats_stpkgs_missing"]),
    ("commands::system::stats::page", &["stats_stbot", "stats_stsys", "stats_strepo", "stats_systasks"]),
    ("commands::system::stats::processes", &["stats_systasks"]),
    ("commands::system::stats::repo", &["stats_strepo"]),
    ("commands::system::stats::system", &["stats_stsys"]),
    ("commands::tasks::cancel::menu", &["cancelall_menu", "cancelall_menu_all", "cancelall_menu_user"]),
    ("commands::tasks::cancel::no_task", &["cancel_replies"]),
    ("commands::tasks::destination::picker::remote::view::accounts_page", &["gdl_tokens", "rcl_configs"]),
    ("commands::tasks::destination::picker::remote::view::no_drives", &["gdl_no_drives"]),
    ("commands::tasks::destination::picker::remote::view::page", &["gdl_page", "rcl_page"]),
    ("commands::tasks::destination::picker::remote::view::roots_page", &["gdl_drives", "rcl_remotes"]),
    ("commands::tasks::destination::picker::render", &["dest_picker_dump", "dest_picker_category"]),
    ("commands::tasks::link::too_big", &["link_too_big"]),
    ("commands::tasks::seedr::result", &["seedr_result"]),
    ("commands::tasks::seedr::status", &["seedr_status"]),
    ("commands::tasks::seedr::stopped", &["seedr_stopped"]),
    ("commands::tasks::seedr::tag", &["seedr_result"]),
    ("dispatch::router::plugin::markup::plugin_reply", &["router_plugin_reply"]),
    ("dispatch::router::plugin::rendered", &["router_plugin_reply"]),
    ("ui::done::clone::render", &["done_mirror_file"]),
    ("ui::done::hosts::render", &["done_hosts"]),
    ("ui::done::finished", &["done_mirror_file", "done_leech_group"]),
    ("ui::done::mirror::render", &["done_mirror_file"]),
    ("ui::done::stopped::render", &["prompt_cancelled", "done_upload_error", "done_limit_breached"]),
    ("ui::done::stopped::started", &["done_started"]),
    ("ui::started::started", &["keys_started"]),
    ("ui::started::message", &["done_web_started"]),
    ("dispatch::handler::tag", &["done_upload_error"]),
    ("ui::done::youtube::render", &["done_youtube_video", "done_youtube_playlist"]),
    ("commands::plugins::settings::shown", &["plugins_settings"]),
    ("commands::plugins::settings::title", &["plugins_settings"]),
    ("commands::system::export::stopped", &["export_timeout"]),
    ("commands::system::help::menu", &["system_help"]),
    ("commands::system::help::topic", &["system_help_pages"]),
    ("ui::live::render", &["status_pages_open", "status_pages_next"]),
    ("ui::menu::footer", &["plugins_view_owner", "bset_key"]),
    ("ui::menu::grid", &["system_help_mirror", "stats_home", "stats_systasks"]),
    ("ui::menu::keyed", &["plugins_view_owner"]),
    ("ui::prompt::render", &["prompt_choose", "prompt_confirm"]),
    ("ui::render::error", &["refused"]),
    ("ui::status::block", &["status_downloading", "status_seeding", "status_hyperdl"]),
    ("ui::status::buttons", &["status_pages_open", "status_steps", "status_filtered"]),
    ("ui::status::idle", &["status_idle"]),
    ("ui::status::overview", &["status_overview", "status_pages_overview"]),
    ("ui::status::page", &["status_downloading", "status_second_page", "status_empty_filter"]),
    ("ui::usage::card", &["system_help_mirror", "system_help_clone"]),
    ("ui::usage::examples", &["system_help_mirror", "system_help_yt"]),
    ("ui::usage::flag", &["system_help_mirror", "system_help_yt"]),
    ("ui::usage::group", &["system_help_mirror", "system_help_clone"]),
    ("ui::usage::open", &["system_help_mirror"]),
    ("ui::usage::options", &["system_help_mirror", "system_help_yt"]),
    ("ui::usage::rows", &["system_help_mirror"]),
    ("ui::unfinished::entry", &["unfinished_notice"]),
];

fn render_functions(module: &str, source: &str) -> Vec<String> {
    if module.starts_with("commands::settings::") {
        return Vec::new();
    }
    let tests = source
        .match_indices("\n#[cfg(test)]\n")
        .find(|(at, m)| ["mod ", "pub mod ", "pub(crate) mod "].iter().any(|p| source[at + m.len()..].starts_with(p)));
    let code = tests.map_or(source, |(at, _)| &source[..at]);
    let returns = ["-> Rendered", "-> Result<Rendered", "-> Option<Rendered"];
    code.match_indices("fn ")
        .filter(|(at, _)| code[..*at].ends_with(char::is_whitespace))
        .filter_map(|(at, _)| {
            let rest = &code[at + 3..];
            let name = rest.split(|c: char| !c.is_alphanumeric() && c != '_').next()?;
            let signature = &rest[..rest.find(['{', ';'])?];
            returns.iter().any(|r| signature.contains(r)).then(|| format!("{module}::{name}"))
        })
        .collect()
}

fn unshown(
    sources: &[(String, String)],
    views: &[(&str, &[&str])],
    snapshots: &HashMap<String, Option<String>>,
) -> Vec<String> {
    let found: BTreeSet<String> =
        sources.iter().flat_map(|(module, source)| render_functions(module, source)).collect();
    let mut wrong = Vec::new();
    for function in &found {
        match views.iter().find(|(view, _)| view == function) {
            None | Some((_, [])) => wrong.push(format!("{function} has no snapshot")),
            Some((_, names)) => wrong.extend(
                names
                    .iter()
                    .filter(|n| !matches!(snapshots.get(**n), Some(Some(_))))
                    .map(|n| format!("{function}: no single `{n}`")),
            ),
        }
    }
    wrong.extend(
        views.iter().filter(|(view, _)| !found.contains(*view)).map(|(view, _)| format!("{view} renders nothing")),
    );
    wrong
}

#[test]
fn every_view_has_a_snapshot() {
    let src = krate().join("src");
    let sources: Vec<(String, String)> = files(&src, "rs")
        .into_iter()
        .filter_map(|path| {
            let module = path.strip_prefix(&src).unwrap().with_extension("");
            let module: Vec<_> = module.iter().map(|part| part.to_string_lossy().into_owned()).collect();
            let test_only = module[0] == "testing" || module.last().is_some_and(|m| m == "tests");
            (!test_only).then(|| (module.join("::"), fs::read_to_string(&path).unwrap()))
        })
        .collect();
    let wrong = unshown(&sources, VIEWS, &snapshots());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_render_function_without_a_snapshot_fails() {
    let snapshots = snapshots();
    let source = |body: &str| vec![("link".to_owned(), format!("pub fn too_big(tr: &Tr) -> Rendered {{}}\n{body}"))];
    let views: &[(&str, &[&str])] = &[("link::too_big", &["link_too_big"])];
    assert!(unshown(&source(""), views, &snapshots).is_empty());
    let new = "async fn card(\n    tr: &Tr,\n) -> Result<Rendered, HandlerError> {}\n#[cfg(test)]\nmod tests {\nfn shown() -> Rendered {}\n}";
    assert_eq!(unshown(&source(new), views, &snapshots), ["link::card has no snapshot"]);
    assert_eq!(
        unshown(&source(""), &[("link::too_big", &["link_nope"])], &snapshots),
        ["link::too_big: no single `link_nope`"]
    );
    assert_eq!(unshown(&source(""), &[("link::too_big", &[])], &snapshots), ["link::too_big has no snapshot"]);
    assert_eq!(unshown(&[], views, &snapshots), ["link::too_big renders nothing"]);
}
