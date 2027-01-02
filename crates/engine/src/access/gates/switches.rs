//! The `DISABLE_*` switches, refusing every role. `check`: whether a switch stops a task, or `-stream` clashes with a
//! flag needing all files; `command`: whether a command or provider is switched off; `default_upload`: the cloud for a
//! task naming none; `Task::fits_any_disk`: torrents taken a few files at a time. `DISABLE_PLUGINS`: see `/plugins`.

use rmlx_types::{Destination, EngineHint, OptionValue, Settings, Source, TaskOptions, TaskSpec};

use super::Refusal;

#[derive(Debug, Clone, Copy)]
pub struct Task<'a> {
    pub engine: &'a EngineHint,
    pub opts: &'a TaskOptions,
    pub dest: &'a Destination,
    pub source: Option<&'a Source>,
}

impl<'a> From<&'a TaskSpec> for Task<'a> {
    fn from(spec: &'a TaskSpec) -> Self {
        Self { engine: &spec.engine, opts: &spec.opts, dest: &spec.dest, source: Some(&spec.source) }
    }
}

impl Task<'_> {
    fn engine(&self, name: &str) -> bool {
        matches!(self.engine, EngineHint::Named(n) if n == name)
    }

    fn streams(&self) -> bool {
        let opts = self.opts;
        matches!(self.dest, Destination::Telegram { .. })
            && opts.seed.is_none()
            && opts.extract.is_none()
            && opts.compress.is_none()
            && !opts.join
            && opts.folder.is_none()
            && opts.merge.is_none()
            && !opts.debrid
            && !opts.real_debrid
            && !self.engine("seedr")
    }

    pub(crate) fn fits_any_disk(&self) -> bool {
        self.streams() && self.torrent()
    }

    pub(super) fn torrent(&self) -> bool {
        self.engine("qbittorrent")
            || match self.source {
                Some(Source::Magnet(_) | Source::TorrentFile(_)) => true,
                Some(Source::Url(url)) => url.expose().ends_with(".torrent"),
                _ => false,
            }
    }
}

type Row = (&'static str, &'static str, fn(&Task<'_>) -> bool);

const TABLE: &[Row] = &[
    ("DISABLE_YTDLP", "gate.ytdlp_disabled", |t| t.engine("ytdlp")),
    ("DISABLE_JD", "gate.jd_disabled", |t| t.engine("jdownloader") || matches!(t.source, Some(Source::DlcFile(_)))),
    ("DISABLE_NZB", "gate.nzb_disabled", |t| t.engine("sabnzbd") || matches!(t.source, Some(Source::NzbFile(_)))),
    ("DISABLE_SEEDR", "gate.seedr_disabled", |t| t.engine("seedr")),
    ("DISABLE_LEECH", "gate.leech_disabled", |t| matches!(t.dest, Destination::Telegram { .. })),
    ("DISABLE_MIRROR", "gate.mirror_disabled", |t| {
        !matches!(t.dest, Destination::Telegram { .. } | Destination::Ext { .. } | Destination::Hosts(_))
    }),
    ("DISABLE_BULK", "gate.bulk_disabled", |t| t.opts.bulk.is_some()),
    ("DISABLE_MULTI", "gate.multi_disabled", |t| t.source.is_none() && t.opts.multi > 1),
    ("DISABLE_SEED", "gate.seed_disabled", |t| t.opts.seed.is_some()),
    ("DISABLE_FF_MODE", "gate.ff_mode_disabled", |t| t.opts.ffmpeg.is_some()),
    ("DISABLE_SCREENSHOTS", "gate.screenshots_disabled", |t| t.opts.screenshots.is_some()),
    ("DISABLE_TORRENTS", "gate.qbit_disabled", |t| t.engine("qbittorrent")),
    ("DISABLE_TORRENTS", "gate.torrents_disabled", |t| t.torrent()),
    ("DISABLE_MEGA", "gate.mega_disabled", |t| matches!(t.source, Some(Source::MegaLink(_)))),
    ("DISABLE_MEGA", "gate.mega_off", |t| t.engine("mega") || matches!(t.dest, Destination::Mega)),
    ("DISABLE_QBIT", "gate.qbittorrent_disabled", |t| t.engine("qbittorrent")),
    ("DISABLE_ARIA2", "gate.aria2_disabled", |t| t.engine("aria2")),
    ("DISABLE_RCLONE", "gate.rclone_disabled", |t| {
        t.engine("rclone")
            || matches!(t.source, Some(Source::RclonePath(_)))
            || matches!(t.dest, Destination::Rclone { .. })
    }),
    ("DISABLE_GDRIVE", "gate.gdrive_disabled", |t| {
        t.engine("gdrive")
            || matches!(t.source, Some(Source::GDriveId(_)))
            || matches!(t.dest, Destination::GDrive { .. })
    }),
];

const COMMANDS: &[(&str, &str, &str)] = &[
    ("rss", "DISABLE_RSS", "gate.rss_disabled"),
    ("search", "DISABLE_SEARCH", "gate.search_disabled"),
    ("stream", "DISABLE_STREAM", "gate.stream_disabled"),
    ("qbittorrent", "DISABLE_QBIT", "gate.qbittorrent_disabled"),
    ("aria2", "DISABLE_ARIA2", "gate.aria2_disabled"),
    ("rclone", "DISABLE_RCLONE", "gate.rclone_disabled"),
    ("gdrive", "DISABLE_GDRIVE", "gate.gdrive_disabled"),
    ("qbittorrent", "DISABLE_TORRENTS", "gate.torrents_disabled"),
];

fn on(settings: &dyn Settings, key: &str) -> bool {
    settings.get(key) == Some(OptionValue::Bool(true))
}

pub fn check(task: &Task<'_>, settings: &dyn Settings) -> Result<(), Refusal> {
    if task.opts.stream.is_some() && !(task.streams() && (task.source.is_none() || task.torrent())) {
        return Err(Refusal::new("gate.stream_whole", &[]));
    }
    match TABLE.iter().find(|(key, _, stops)| stops(task) && on(settings, key)) {
        Some((_, refusal, _)) => Err(Refusal::new(refusal, &[])),
        None => Ok(()),
    }
}

pub fn command(id: &str, settings: &dyn Settings) -> Result<(), Refusal> {
    match COMMANDS.iter().find(|(command, key, _)| *command == id && on(settings, key)) {
        Some((_, _, refusal)) => Err(Refusal::new(refusal, &[])),
        None => Ok(()),
    }
}

pub fn default_upload(prefers_drive: bool, settings: &dyn Settings) -> Destination {
    let drive = if prefers_drive { !on(settings, "DISABLE_GDRIVE") } else { on(settings, "DISABLE_RCLONE") };
    if drive { Destination::GDrive { id: None, index: None } } else { Destination::Rclone { path: None } }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use rmlx_types::{
        Destination, EngineHint, Ffmpeg, OptionValue, Origin, Secret, Settings, Source, TaskOptions, TaskSpec, UserId,
    };

    use super::{Task, check, command, default_upload};
    use crate::config::i18n::I18n;

    struct On(&'static str);

    impl Settings for On {
        fn get(&self, key: &str) -> Option<OptionValue> {
            HashMap::from([(self.0, OptionValue::Bool(true))]).get(key).cloned()
        }
    }

    #[test]
    fn only_a_plain_torrent_leech_streams() {
        let leech = spec(Source::Magnet("magnet:?x".into()), "", Destination::leech());
        assert!(Task::from(&leech).fits_any_disk());
        let link = |url: &str| spec(Source::Url(Secret::new(url)), "", Destination::leech());
        assert!(Task::from(&link("https://h/a.torrent")).fits_any_disk());
        assert!(!Task::from(&link("https://h/a.mkv")).fits_any_disk());

        let forced = |change: fn(&mut TaskSpec)| {
            let mut spec = leech.clone();
            spec.opts.stream = Some(1);
            change(&mut spec);
            check(&Task::from(&spec), &On("-")).map_err(|r| r.key)
        };
        assert_eq!(forced(|_| {}), Ok(()));
        let whole: [fn(&mut TaskSpec); 8] = [
            |s| s.source = Source::Url(Secret::new("https://h/a.mkv")),
            |s| s.dest = Destination::Mega,
            |s| s.opts.seed = Some(rmlx_types::Seed::default()),
            |s| s.opts.compress = Some(rmlx_types::Archive::default()),
            |s| s.opts.join = true,
            |s| s.opts.debrid = true,
            |s| s.opts.real_debrid = true,
            |s| s.engine = EngineHint::Named("seedr".into()),
        ];
        for change in whole {
            assert_eq!(forced(change), Err("gate.stream_whole"));
        }
    }

    fn spec(source: Source, engine: &str, dest: Destination) -> TaskSpec {
        let engine = if engine.is_empty() { EngineHint::Auto } else { EngineHint::Named(engine.into()) };
        TaskSpec {
            owner: UserId(1),
            origin: Origin::Api { token: 1 },
            source,
            engine,
            opts: TaskOptions::default(),
            dest,
        }
    }

    #[test]
    fn each_switch_stops_only_its_feature() {
        let url = || Source::Url(Secret::new("https://example.com/a.zip"));
        let host = || Destination::Ext { provider: "gofile".into(), params: Default::default() };
        let seed = TaskOptions { seed: Some(Default::default()), ..TaskOptions::default() };
        let ff = TaskOptions { ffmpeg: Some(Ffmpeg::Presets(vec!["x".into()])), ..TaskOptions::default() };
        let magnet = || Source::Magnet("magnet:?xt=urn:btih:abc".into());
        let cases = [
            ("DISABLE_LEECH", spec(url(), "", Destination::leech()), "Uploads to Telegram (leech) are turned off"),
            (
                "DISABLE_MIRROR",
                spec(url(), "", Destination::Rclone { path: None }),
                "Uploads to the cloud (mirror) are turned off",
            ),
            ("DISABLE_SEED", TaskSpec { opts: seed, ..spec(url(), "", host()) }, "Seeding is turned off"),
            ("DISABLE_FF_MODE", TaskSpec { opts: ff, ..spec(url(), "", host()) }, "FFmpeg commands"),
            ("DISABLE_TORRENTS", spec(magnet(), "", host()), "Torrents and magnet links are turned off"),
            ("DISABLE_TORRENTS", spec(magnet(), "qbittorrent", host()), "Torrents are turned off"),
            (
                "DISABLE_MEGA",
                spec(Source::MegaLink(Secret::new("https://mega.nz/x")), "", host()),
                "MEGA links are turned off",
            ),
            ("DISABLE_YTDLP", spec(url(), "ytdlp", host()), "Downloads from video sites (yt-dlp)"),
        ];
        let i18n = I18n::embedded().expect("loads");
        for (switch, task, message) in &cases {
            let refusal = check(&Task::from(task), &On(switch)).expect_err(switch);
            let text = i18n.text("en", refusal.key, &[]).expect("renders");
            assert!(text.starts_with(message), "{switch}: {text}");
            for (other, _, _) in &cases {
                let on = |s| check(&Task::from(task), &On(s));
                if other != switch {
                    assert_eq!(on(other), Ok(()), "{other} stops {switch}'s task");
                }
            }
        }
        assert_eq!(check(&Task::from(&spec(url(), "", host())), &On("DISABLE_MIRROR")), Ok(()));
        let hosts = Destination::Hosts(vec!["gofile".into()]);
        assert_eq!(check(&Task::from(&spec(url(), "", hosts)), &On("DISABLE_MIRROR")), Ok(()));
        let video = |dest, switch| check(&Task::from(&spec(url(), "ytdlp", dest)), &On(switch)).map_err(|r| r.key);
        assert_eq!(video(Destination::leech(), "DISABLE_LEECH"), Err("gate.leech_disabled"));
        assert_eq!(video(Destination::Rclone { path: None }, "DISABLE_MIRROR"), Err("gate.mirror_disabled"));
    }

    #[test]
    fn a_switched_off_service_is_refused_however_it_is_named() {
        let url = || Source::Url(Secret::new("https://example.com/a.zip"));
        let drive = || Destination::GDrive { id: None, index: None };
        let rclone = || Destination::Rclone { path: None };
        let leech = Destination::leech;
        let cases = [
            ("DISABLE_QBIT", "qbittorrent", vec![spec(url(), "qbittorrent", leech())]),
            ("DISABLE_ARIA2", "aria2", vec![spec(url(), "aria2", leech())]),
            (
                "DISABLE_RCLONE",
                "rclone",
                vec![spec(Source::RclonePath("r:a".into()), "", leech()), spec(url(), "", rclone())],
            ),
            (
                "DISABLE_GDRIVE",
                "gdrive",
                vec![spec(Source::GDriveId("abc".into()), "", leech()), spec(url(), "", drive())],
            ),
        ];
        let i18n = I18n::embedded().expect("loads");
        for (switch, id, tasks) in &cases {
            for task in tasks {
                let refusal = check(&Task::from(task), &On(switch)).expect_err(switch);
                assert!(i18n.text("en", refusal.key, &[]).expect("renders").ends_with("turned off on this bot."));
                assert_eq!(check(&Task::from(task), &On("-")), Ok(()), "{switch} off");
            }
            assert!(command(id, &On(switch)).is_err());
            assert_eq!(command(id, &On("-")), Ok(()));
        }
        let magnet = spec(Source::Magnet("magnet:?x".into()), "", leech());
        for switch in ["DISABLE_QBIT", "DISABLE_ARIA2"] {
            assert_eq!(check(&Task::from(&magnet), &On(switch)), Ok(()), "other engines take it");
        }
        assert_eq!(default_upload(true, &On("-")), drive());
        assert_eq!(default_upload(false, &On("-")), rclone());
        assert_eq!(default_upload(true, &On("DISABLE_GDRIVE")), rclone());
        assert_eq!(default_upload(false, &On("DISABLE_RCLONE")), drive());
    }

    #[test]
    fn mega_off_stops_uploads_and_copies_and_torrents_off_stops_qbittorrent() {
        let url = || Source::Url(Secret::new("https://example.com/a.zip"));
        let link = || Source::MegaLink(Secret::new("https://mega.nz/file/x"));
        let copy = TaskSpec { engine: EngineHint::Clone, ..spec(link(), "", Destination::Mega) };
        let i18n = I18n::embedded().expect("loads");
        for task in [spec(url(), "", Destination::Mega), copy] {
            assert_eq!(check(&Task::from(&task), &On("-")), Ok(()));
            let refusal = check(&Task::from(&task), &On("DISABLE_MEGA")).expect_err("MEGA is off");
            assert!(i18n.text("en", refusal.key, &[]).expect("renders").ends_with("turned off on this bot."));
        }
        assert_eq!(command("qbittorrent", &On("-")), Ok(()));
        let refusal = command("qbittorrent", &On("DISABLE_TORRENTS")).expect_err("torrents are off");
        assert_eq!(refusal.key, "gate.torrents_disabled");
    }
}
