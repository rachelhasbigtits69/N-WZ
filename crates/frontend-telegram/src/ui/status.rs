//! The status page. `page`: one filtered, paged list of tasks; `block`: one task with its own buttons, its `details`
//! folded and its names left out under `SAFE_MODE`; `overview`: tasks and speed in each state; `idle`: the page with no
//! tasks; `sure`: asks before a cancel; `code`, `shown`, `state`: state codes, filtering and words; `kind`, `engine`,
//! `input`, `output`: what a task does, with what, from where and to where; `chosen`: the engine unless `input` already
//! says it; `buttons`: paging, filters with tasks behind
//! them and page steps; `machine`: the server's load; `View`: filter, page and step; `link`: to a task's command.

use std::time::SystemTime;

use rmlx_engine::core::tasks::{TaskInfo, TaskMode};
use rmlx_engine::stats::Sample;
use rmlx_telegram::markup;
use rmlx_types::{Destination, EngineHint, Origin, Snapshot, Source, State, StepId};

use crate::dispatch::handler::Ctx;
use crate::settings::suffix;
use crate::ui::card::facts;
use crate::ui::format::{bar, decimal, program, share, size, time};
use crate::ui::menu::{self, grid, run_button};
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

#[derive(Debug, Clone)]
pub struct Row {
    pub task: TaskInfo,
    pub telegram: Option<i64>,
    pub by: Rendered,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct View {
    pub filter: &'static str,
    pub page: i64,
    pub step: i64,
    pub mine: bool,
    pub info: bool,
}

impl Default for View {
    fn default() -> Self {
        Self { filter: "ALL", page: 1, step: 1, mine: false, info: false }
    }
}

#[derive(Debug)]
pub struct Env<'a> {
    pub tr: &'a Tr,
    pub now: SystemTime,
    pub stats: &'a Sample,
    pub limit: usize,
    pub safe: bool,
}

const NAME: usize = 80;

const STEPS: [i64; 7] = [1, 2, 4, 6, 8, 10, 15];

pub const FILTERS: [&str; 17] =
    ["ALL", "DL", "UP", "QD", "QU", "AR", "EX", "SD", "CL", "CM", "SP", "SV", "FF", "MD", "PR", "PA", "CK"];

pub(crate) fn code(task: &TaskInfo) -> &'static str {
    if task.state == State::Downloading && task.engine == EngineHint::Clone { "CL" } else { stage(task.state) }
}

pub(crate) const fn stage(state: State) -> &'static str {
    match state {
        State::QueuedDownload => "QD",
        State::QueuedUpload => "QU",
        State::Uploading => "UP",
        State::Seeding => "SD",
        State::Processing(StepId::Extract) => "EX",
        State::Processing(StepId::Compress) => "AR",
        State::Processing(StepId::Split) => "SP",
        State::Processing(StepId::SampleVideo) => "SV",
        State::Processing(StepId::Convert) => "CM",
        State::Processing(StepId::FfmpegCustom) => "FF",
        State::Processing(StepId::Metadata) => "MD",
        State::Processing(_) => "PR",
        _ => "DL",
    }
}

pub(crate) fn shown(code: &str, filter: &str) -> bool {
    filter == "ALL" || code == filter || (filter == "DL" && !FILTERS.contains(&code))
}

pub(crate) fn state(tr: &Tr, code: &str) -> String {
    tr.get(&format!("tg_status.state.{}", code.to_ascii_lowercase()), &[])
}

pub(crate) fn kind(tr: &Tr, task: &TaskInfo) -> String {
    let key = match (&task.dest, &task.engine) {
        (Destination::YouTube, _) => "youtube",
        (Destination::Hosts(_), _) => "hosts",
        (_, EngineHint::Clone) => "clone",
        _ if task.mode == TaskMode::Leech => "leech",
        _ => "mirror",
    };
    tr.get(&format!("tg_status.kind.{key}"), &[])
}

fn engine(task: &TaskInfo) -> String {
    let used = &task.progress.detail.engine;
    match &task.engine {
        EngineHint::Named(name) if used.is_empty() => program(name),
        EngineHint::Named(name) if !used.to_lowercase().replace('-', "").contains(&name.to_lowercase()) => {
            format!("{used} ({})", program(name))
        }
        _ => used.clone(),
    }
}

pub(crate) fn chosen(tr: &Tr, task: &TaskInfo) -> String {
    match &task.engine {
        EngineHint::Named(name) => Some(program(name)).filter(|name| *name != input(tr, task)).unwrap_or_default(),
        _ => String::new(),
    }
}

pub(crate) fn input(tr: &Tr, task: &TaskInfo) -> String {
    let key = match &task.source {
        Source::Url(url) if url.expose().split(['?', '#']).next().is_some_and(|u| u.ends_with(".torrent")) => "torrent",
        Source::Magnet(_) | Source::TorrentFile(_) => "torrent",
        Source::NzbFile(_) => "usenet",
        Source::TgMessage { .. } | Source::TgPublic { .. } => "telegram",
        Source::RclonePath(_) => "rclone",
        Source::GDriveId(_) => "gdrive",
        Source::MegaLink(_) => "mega",
        Source::Ext { provider, .. } => return program(provider),
        _ => match &task.engine {
            EngineHint::Named(name) if name == "qbittorrent" => "torrent",
            EngineHint::Named(name) if name == "ytdlp" || name == "jdownloader" => return program(name),
            _ => "link",
        },
    };
    tr.get(&format!("tg_status.place.{key}"), &[])
}

pub(crate) fn output(tr: &Tr, task: &TaskInfo) -> String {
    let key = match &task.dest {
        Destination::Telegram { .. } | Destination::TgClone { .. } => "telegram",
        Destination::GDrive { .. } => "gdrive",
        Destination::Rclone { .. } => "rclone",
        Destination::Mega => "mega",
        Destination::YouTube => "youtube",
        Destination::Hosts(_) => "hosts",
        Destination::Named(name) => return program(name),
        _ => return String::new(),
    };
    tr.get(&format!("tg_status.place.{key}"), &[])
}

#[must_use]
pub fn page(rows: &[Row], view: &mut View, env: &Env<'_>) -> Option<Rendered> {
    let (tr, all) = (env.tr, rows);
    let rows: Vec<&Row> = rows.iter().filter(|r| shown(code(&r.task), view.filter)).collect();
    let limit = env.limit.max(1);
    let pages = rows.len().max(1).div_ceil(limit);
    view.page = (view.page - 1).rem_euclid(pages as i64) + 1;
    let start = (view.page as usize - 1) * limit;
    if rows.is_empty() && view.filter == "ALL" {
        return None;
    }
    let mut r = Rendered::title(tr.get("tg_status.title", &[])).about(rows.len().to_string());
    if view.filter != "ALL" {
        r = r.about(state(tr, view.filter));
    }
    for (n, row) in rows.iter().enumerate().skip(start).take(limit) {
        r = block(r, n + 1, row, env).rule();
    }
    if rows.is_empty() {
        r = r.note(tr.get("tg_status.no_active", &[]));
    }
    r = machine(r, tr, env.stats, all);
    if rows.len() > 30 {
        r = r.remark(tr.get("tg_status.step", &[("step", &view.step.to_string())]));
    }
    Some(buttons(r, tr, view, all, rows.len(), pages))
}

fn speed<'a>(rows: impl IntoIterator<Item = &'a Row>, filter: &str) -> u64 {
    let one = |r: &Row| match (&r.task.progress.detail.torrent, filter) {
        (Some(torrent), "SD") => torrent.upload_speed,
        _ => r.task.progress.speed,
    };
    rows.into_iter().filter(|r| code(&r.task) == filter).map(one).sum()
}

fn button(text: impl Into<String>, action: &str, args: &str) -> Option<Button> {
    menu::button(text.into(), "status", action, args)
}

fn buttons(r: Rendered, tr: &Tr, view: &View, all: &[Row], count: usize, pages: usize) -> Rendered {
    let here = button(format!("{}/{pages}", view.page), "ref", "");
    let r = r.row([button("←", "pre", ""), here, button("→", "nex", "")].into_iter().flatten());
    let info = button(tr.get("tg_status.overview", &[]), "ov", "").filter(|_| !view.mine);
    let mut r = r.row(button(tr.get("tg_status.refresh", &[]), "ref", "").into_iter().chain(info));
    if view.filter != "ALL" || count > 20 {
        let used = |f: &str| f == "ALL" || all.iter().any(|row| shown(code(&row.task), f));
        let others = FILTERS.into_iter().filter(|f| *f != view.filter && used(f));
        r = grid(r, others.filter_map(|f| button(state(tr, f), "st", f)).collect(), 2);
    }
    if count > 30 {
        let steps =
            STEPS.iter().filter_map(|n| Some(button(n.to_string(), "ps", &n.to_string())?.chosen(*n == view.step)));
        r = r.row(steps);
    }
    r
}

#[must_use]
pub fn overview(tr: &Tr, rows: &[Row], stats: &Sample) -> Rendered {
    let used = FILTERS.into_iter().skip(1).filter_map(|filter| {
        let tasks = rows.iter().filter(|r| shown(code(&r.task), filter)).count();
        let speed = if matches!(filter, "DL" | "UP" | "SD") { rate(speed(rows, filter)) } else { String::new() };
        (tasks > 0).then(|| (state(tr, filter), facts([tasks.to_string(), speed])))
    });
    let title = Rendered::title(tr.get("tg_status.title", &[])).about(tr.get("tg_status.info", &[]));
    machine(title.fields(used), tr, stats, rows).row(button(tr.get("menu.back", &[]), "ref", ""))
}

fn rate(speed: u64) -> String {
    format!("{}/s", size(speed))
}

fn cut(name: &str) -> String {
    if name.chars().count() <= NAME { name.into() } else { name.chars().take(NAME - 1).chain(['…']).collect() }
}

fn amount(tr: &Tr, p: &Snapshot) -> String {
    match (p.done, p.total) {
        (0, 0) => String::new(),
        (done, 0) => size(done),
        (done, total) => {
            let (done, total) = (size(done), size(total));
            let unit = total.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
            tr.get("tg_status.of", &[("done", done.strip_suffix(unit).unwrap_or(&done)), ("total", &total)])
        }
    }
}

fn block(r: Rendered, number: usize, row: &Row, env: &Env<'_>) -> Rendered {
    let (tr, task, p) = (env.tr, &row.task, &row.task.progress);
    let t = |key: &str| tr.get(&format!("tg_status.{key}"), &[]);
    let code = code(task);
    let word =
        if code == "DL" && p.detail.stage.contains('.') { tr.get(&p.detail.stage, &[]) } else { state(tr, code) };
    let word = match link(&task.origin) {
        Some(url) => Rendered::new().link(word, url),
        None => word.into(),
    };
    let name = match task.name.as_str() {
        _ if env.safe => t("safe_name"),
        "" => t("fetching"),
        name => cut(name),
    };
    let mut r = r.plain("\n").bold(format!("{number}. {name}"));
    if code != "SD" {
        let done = share(p.done, p.total).min(100.0);
        r = r.plain("\n").code(format!("❯\u{a0}{}", bar(done))).plain(" ").bold(format!("{done}%"));
    }
    let done = if code == "SD" { size(p.total) } else { amount(tr, p) };
    let done = if done.is_empty() { t("starting") } else { done };
    let r = r.rows([
        (t("row.status"), Rendered::new().bold(word)),
        (t("row.done"), done.into()),
        (t("row.user"), Rendered::new().bold(row.by.clone())),
    ]);
    let id = task.id.0.to_string();
    let tap = |key: &str, action: &str, style| Some(button(t(key), action, &id)?.styled(style));
    let files = p.detail.torrent.is_some() && matches!(code, "DL" | "QD");
    let taps = [
        tap("cancel_line", "x", ButtonStyle::Danger),
        tap("select", "sel", ButtonStyle::Primary).filter(|_| files),
        tap("start_now", "fs", ButtonStyle::Success).filter(|_| matches!(code, "QD" | "QU")),
    ];
    let r = r.fields(details(row, env, code)).plain("\n");
    taps.into_iter().flatten().enumerate().fold(r, |r, (n, tap)| r.plain(if n > 0 { "\u{a0} " } else { "" }).tap(tap))
}

fn details(row: &Row, env: &Env<'_>, code: &str) -> Vec<(String, Rendered)> {
    let (tr, task, p) = (env.tr, &row.task, &row.task.progress);
    let (detail, torrent) = (&p.detail, p.detail.torrent.clone().unwrap_or_default());
    let mut rows = Vec::new();
    let mut add = |key: &str, value: Rendered| {
        if !value.text().is_empty() {
            rows.push((tr.get(&format!("tg_status.row.{key}"), &[]), value));
        }
    };
    let speed = if code == "SD" { torrent.upload_speed } else { p.speed };
    if speed > 0 || matches!(code, "DL" | "UP" | "SD") {
        add("speed", Rendered::new().bold(rate(speed)));
    }
    if let Some(left) = p.total.saturating_sub(p.done).checked_div(p.speed).filter(|_| p.total > 0 && code != "SD") {
        add("eta", time(left).into());
    }
    add("past", time(env.now.duration_since(task.added).unwrap_or_default().as_secs()).into());
    add("engine", engine(task).into());
    if detail.torrent.is_some() && code == "DL" {
        add("peers", format!("{}/{}", torrent.seeders, torrent.leechers).into());
    }
    if code == "SD" {
        add("ratio", decimal(f64::from(torrent.ratio_milli) / 1000.0, 3).into());
        add("seeded", time(torrent.seeding_secs).into());
        add("sent", size(torrent.uploaded).into());
    }
    if !detail.sub_name.is_empty() {
        let (done, all) = detail.count;
        let all = if all == 0 { "?".to_owned() } else { all.to_string() };
        let count = Rendered::from(tr.get("tg_status.of", &[("done", &done.to_string()), ("total", &all)]));
        add("file", if env.safe { count } else { count.plain(" ").code(cut(&detail.sub_name)) });
    }
    add("mode", kind(tr, task).into());
    add("upload", output(tr, task).into());
    if let Some(id) = row.telegram {
        add("user_id", Rendered::new().code(id.to_string()));
    }
    add("task", Rendered::new().code(task.id.0.to_string()));
    rows
}

pub(crate) fn sure(tr: &Tr, task: &TaskInfo, by: Rendered, safe: bool) -> Rendered {
    let t = |key: &str| tr.get(&format!("tg_status.{key}"), &[]);
    let name =
        if safe || task.name.is_empty() { None } else { Some((t("row.name"), Rendered::new().bold(cut(&task.name)))) };
    let done =
        Some(amount(tr, &task.progress)).filter(|done| !done.is_empty()).map(|done| (t("row.done"), done.into()));
    let rows = name.into_iter().chain(done).chain([(t("row.user"), Rendered::new().bold(by))]);
    let id = task.id.0.to_string();
    let yes = button(t("cancelall.yes"), "xy", &id).map(|b| b.styled(ButtonStyle::Danger));
    let no = button(t("cancel.keep"), "xn", &id).map(|b| b.styled(ButtonStyle::Success));
    Rendered::title(t("cancel.sure")).rows(rows).row(yes.into_iter().chain(no))
}

pub(crate) fn link(origin: &Origin) -> Option<String> {
    let (chat, message) = origin.telegram()?;
    let id = -(chat.chat + 1_000_000_000_000);
    if id <= 0 {
        return None;
    }
    Some(match chat.thread {
        Some(thread) => format!("https://t.me/c/{id}/{thread}/{message}"),
        None => format!("https://t.me/c/{id}/{message}"),
    })
}

fn machine(r: Rendered, tr: &Tr, s: &Sample, rows: &[Row]) -> Rendered {
    let load = [
        ("cpu", format!("{:.0}", s.cpu)),
        ("ram", format!("{:.0}", share(s.ram_used, s.ram_total))),
        ("free", size(s.disk_free)),
        ("up", time(s.uptime.as_secs())),
        ("dl", rate(speed(rows, "DL"))),
        ("ul", rate(speed(rows, "UP") + speed(rows, "SD"))),
    ];
    let load: Vec<(&str, &str)> = load.iter().map(|(key, value)| (*key, value.as_str())).collect();
    r.plain("\n").blockquote(markup::read::<Rendered>(&tr.get("tg_status.machine", &load)), true)
}

pub(crate) fn idle(ctx: &Ctx, tr: &Tr) -> Rendered {
    let suffix = suffix(ctx);
    let t = |key: &str| tr.get(&format!("tg_status.idle.{key}"), &[("suffix", &suffix)]);
    let ways = ["leech", "mirror", "mine", "user"].map(|key| (t(&format!("{key}_command")), t(key)));
    let r = Rendered::title(tr.get("tg_status.title", &[])).about("0").note(t("title")).fields(ways);
    machine(r, tr, &ctx.stats.latest(), &[]).row(run_button(t("help"), "help"))
}

#[cfg(test)]
mod tests;
