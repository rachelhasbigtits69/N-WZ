//! Tests status page rendering for each task state, filters, paging buttons, the overview and engine names.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use rmlx_engine::config::i18n::I18n;
use rmlx_engine::core::tasks::{TaskInfo, TaskMode};
use rmlx_types::{
    ChatRef, Destination, Detail, EngineHint, OptionValue, Origin, Secret, Settings, Snapshot, Source, State, StepId,
    TaskId, TaskOptions, TorrentStats, UserId,
};

use super::{Env, Row, View, chosen, overview, page};
use crate::dispatch::callback::MAX_DATA;
use crate::testing::sample;
use crate::ui::render::{Action, Rendered, Tr};

const MIB: u64 = 1 << 20;

struct En;

impl Settings for En {
    fn get(&self, _: &str) -> Option<OptionValue> {
        None
    }
}

pub fn tr() -> Tr {
    Tr::new(Arc::new(I18n::embedded().unwrap()), &En)
}

pub fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)
}

pub fn row(id: u64, state: State) -> Row {
    let task = TaskInfo {
        id: TaskId(id),
        owner: UserId(7),
        state,
        progress: Snapshot {
            done: 300 * MIB,
            total: 1000 * MIB,
            speed: 5 * MIB,
            detail: Detail { engine: "Aria2 v1.37.0".into(), ..Detail::default() },
        },
        origin: Origin::Telegram { chat: ChatRef { chat: -1_001_234_567_890, thread: None }, message: 55 },
        mode: TaskMode::Leech,
        engine: EngineHint::Auto,
        source: Source::Magnet("magnet:?xt=urn:btih:abc".into()),
        dest: Destination::leech(),
        opts: TaskOptions::default(),
        name: format!("file-{id}.mkv"),
        added: now() - Duration::from_secs(90),
    };
    Row { task, telegram: Some(9001), by: Rendered::new().mention("User", 9001) }
}

pub fn show(rows: &[Row], view: &mut View) -> Option<Rendered> {
    let (tr, stats) = (tr(), sample());
    page(rows, view, &Env { tr: &tr, now: now(), stats: &stats, limit: 4, safe: false })
}

#[test]
fn safe_mode_shows_no_name() {
    let mut row = row(1, State::Downloading);
    row.task.progress.detail.sub_name = "part-2.bin".into();
    let (tr, stats) = (tr(), sample());
    let env = Env { tr: &tr, now: now(), stats: &stats, limit: 4, safe: true };
    let text = page(&[row], &mut View::default(), &env).unwrap().to_string();
    assert!(text.contains("Name hidden") && !text.contains("file-1") && !text.contains("part-2"), "{text}");
}

#[test]
fn cancelling_asks_first() {
    let row = row(1, State::Downloading);
    insta::assert_snapshot!("status_sure", super::sure(&tr(), &row.task, row.by.clone(), false));
}

#[test]
fn a_page_per_state() {
    let mut torrent = row(1, State::Downloading);
    torrent.task.progress.detail.torrent = Some(TorrentStats { seeders: 12, leechers: 3, ..TorrentStats::default() });
    torrent.task.progress.detail.sub_name = "part-2.bin".into();
    torrent.task.progress.detail.count = (1, 3);
    torrent.task.engine = EngineHint::Named("qbit".into());
    insta::assert_snapshot!("status_downloading", show(&[torrent], &mut View::default()).unwrap());
    let states = [
        ("status_queued_download", State::QueuedDownload),
        ("status_extracting", State::Processing(StepId::Extract)),
        ("status_queued_upload", State::QueuedUpload),
        ("status_uploading", State::Uploading),
    ];
    for (name, state) in states {
        let mut one = row(1, state);
        one.task.mode = TaskMode::Mirror;
        insta::assert_snapshot!(name, show(&[one], &mut View::default()).unwrap());
    }
}

#[test]
fn a_seeding_task() {
    let mut seed = row(3, State::Seeding);
    seed.task.progress.detail.torrent = Some(TorrentStats {
        seeders: 1,
        leechers: 9,
        uploaded: 1500 * MIB,
        ratio_milli: 1500,
        upload_speed: 2 * MIB,
        seeding_secs: 3_725,
    });
    seed.task.origin = Origin::Telegram { chat: ChatRef { chat: 9001, thread: None }, message: 2 };
    insta::assert_snapshot!("status_seeding", show(&[seed], &mut View::default()).unwrap());
}

#[test]
fn a_download_names_its_own_stage_and_a_plain_word_is_left_out() {
    let status = |stage: &str| {
        let mut task = row(5, State::Downloading);
        task.task.progress.detail.stage = stage.into();
        show(&[task], &mut View::default()).unwrap().text()
    };
    assert!(status("tg_nzb.stage.verifying").contains("Verifying"), "{}", status("tg_nzb.stage.verifying"));
    assert!(status("Clone").contains("5 MB/s"), "{}", status("Clone"));
}

#[test]
fn a_chosen_engine_is_named_only_when_the_input_does_not_say_it() {
    let mut task = row(1, State::Downloading).task;
    for (engine, want) in [("ytdlp", ""), ("aria2", "aria2")] {
        (task.source, task.engine) = (Source::Url(Secret::new("https://x.org/a")), EngineHint::Named(engine.into()));
        assert_eq!(chosen(&tr(), &task), want);
    }
}

#[test]
fn a_hyperdl_task() {
    let mut task = row(4, State::Downloading);
    task.task.source = Source::TgPublic { username: "chan".into(), message: 7, last: None };
    task.task.progress.detail.engine = "VaeGram v0.4.0 (HyperDL)".into();
    insta::assert_snapshot!("status_hyperdl", show(&[task], &mut View::default()).unwrap());
}

#[test]
fn nothing_to_show() {
    assert_eq!(show(&[], &mut View::default()), None);
    let mut view = View { filter: "UP", ..View::default() };
    insta::assert_snapshot!("status_empty_filter", show(&[row(1, State::Downloading)], &mut view).unwrap());
}

fn data(r: &Rendered) -> Vec<String> {
    r.keyboard()
        .iter()
        .flatten()
        .map(|b| match &b.action {
            Action::Callback(data) => data.to_string(),
            Action::Url(url) | Action::WebApp(url) => url.clone(),
        })
        .collect()
}

#[test]
fn long_names_still_fit_a_message_and_two_tasks_a_caption() {
    let long = |id| {
        let mut task = row(id, State::Downloading);
        task.task.name = "n".repeat(250);
        task.task.progress.detail.sub_name = "s".repeat(250);
        task.task.progress.detail.count = (100, 300);
        task.task.progress.detail.torrent =
            Some(TorrentStats { seeders: 999, leechers: 999, ..TorrentStats::default() });
        task
    };
    let rows = [1, 2, 3, 4].map(long);
    let length = |rows: &[Row]| show(rows, &mut View::default()).unwrap().text().encode_utf16().count();
    assert!(length(&rows) < 4096, "{}", length(&rows));
    assert!(length(&rows[..2]) <= 1024, "{}", length(&rows[..2]));
}

#[test]
fn a_filtered_page_offers_the_other_filters_that_have_tasks() {
    let rows = [row(1, State::Uploading), row(2, State::Downloading)];
    let r = show(&rows, &mut View { filter: "UP", ..View::default() }).unwrap();
    insta::assert_snapshot!("status_filtered", r);
    assert_eq!(
        data(&r),
        ["status:pre", "status:ref", "status:nex", "status:ref", "status:ov", "status:st:ALL", "status:st:DL"]
    );
    let mine = show(&rows, &mut View { mine: true, ..View::default() }).unwrap();
    assert_eq!(
        data(&mine),
        ["status:pre", "status:ref", "status:nex", "status:ref"],
        "one user's status has no overview and, unfiltered, no filters"
    );
}

#[test]
fn past_thirty_tasks_come_step_buttons() {
    let rows: Vec<Row> = (1..=31).map(|id| row(id, State::Downloading)).collect();
    let r = show(&rows, &mut View { page: 8, step: 4, ..View::default() }).unwrap();
    insta::assert_snapshot!("status_steps", r);
    assert!(data(&r).iter().all(|d| d.len() <= MAX_DATA));
}

#[test]
fn the_overview_counts_and_adds_speeds() {
    let mut rows: Vec<Row> = [State::Downloading, State::Uploading, State::Seeding, State::QueuedDownload]
        .into_iter()
        .enumerate()
        .map(|(i, state)| row(i as u64 + 1, state))
        .collect();
    rows.push(row(9, State::Processing(StepId::Metadata)));
    insta::assert_snapshot!("status_overview", overview(&tr(), &rows, &sample()));
}

#[test]
fn a_second_page_and_wrapping() {
    let rows: Vec<Row> = (1..=6).map(|id| row(id, State::Downloading)).collect();
    let mut view = View { page: 2, ..View::default() };
    insta::assert_snapshot!("status_second_page", show(&rows, &mut view).unwrap());
    let mut view = View { page: 3, ..View::default() };
    show(&rows, &mut view);
    assert_eq!(view.page, 1);
    let mut view = View { page: 0, ..View::default() };
    show(&rows, &mut view);
    assert_eq!(view.page, 2);
}

#[test]
fn a_fan_out_to_two_hosts_is_the_uphoster_engine() {
    let mut task = row(8, State::Uploading);
    task.task.mode = TaskMode::Mirror;
    task.task.dest = Destination::Hosts(vec!["gofile".into(), "pixeldrain".into()]);
    insta::assert_snapshot!("status_uphoster", show(&[task], &mut View::default()).unwrap());
}
