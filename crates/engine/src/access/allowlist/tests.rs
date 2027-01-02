//! Tests that each tool's option allowlist accepts and refuses by role, including a user's written ffmpeg commands.

use rmlx_types::options::ytdlp;
use rmlx_types::{
    Destination, EngineHint, Ffmpeg, OptionValue, Origin, Role, Screenshots, Settings, Source, TaskOptions, TaskSpec,
    UserId,
};

use super::{check, ffmpeg, rclone, sane, setting};
use crate::config::i18n::I18n;

#[test]
fn each_tool_allows_one_option_and_refuses_another_by_name() {
    assert_eq!(rclone::check("--buffer-size:8M|--fast-list"), Ok(()));
    assert_eq!(rclone::check("--fast-list|--config:/etc/rclone.conf"), Err("--config".into()));
    assert_eq!(rclone::check("--rc-addr:0.0.0.0:5572"), Err("--rc-addr".into()));
    assert_eq!(rclone::check("--password-command:sh"), Err("--password-command".into()));
    assert_eq!(rclone::check("--checksum:--config=/x"), Err("--checksum".into()), "a value that is a flag");
    assert_eq!(ytdlp::check("format", Some("bv*+ba")), Ok(()));
    assert_eq!(ytdlp::check("exec", Some("rm -rf /")), Err("exec".into()));
    assert_eq!(ytdlp::check("outtmpl", Some("%(title)s.%(ext)s")), Ok(()));
    assert_eq!(ytdlp::check("outtmpl", Some("../../x")), Err("outtmpl".into()));
    assert_eq!(ytdlp::check("cookiesfrombrowser", None), Err("cookiesfrombrowser".into()));
    assert_eq!(rclone::check("--drive-service-account-file:/x"), Err("--drive-service-account-file".into()));
}

#[test]
fn a_users_flags_and_options_are_checked_and_a_sudos_are_not() {
    let mut spec = TaskSpec {
        owner: UserId(5),
        origin: Origin::Api { token: 1 },
        source: Source::RclonePath("mrcc:gd:a".into()),
        engine: EngineHint::Auto,
        opts: TaskOptions::default(),
        dest: Destination::Mega,
    };
    spec.opts.rclone_flags = Some("--config:x".into());
    assert_eq!(check(&spec, Role::User).unwrap_err().args[0].1, "--config");
    assert!(check(&spec, Role::Sudo).is_ok());
    spec.opts.rclone_flags = None;
    spec.opts.ytdlp_options = Some("{'format': 'b', 'postprocessors': [{'key': 'Exec', 'exec_cmd': 'id'}]}".into());
    assert_eq!(check(&spec, Role::User).unwrap_err().args[0].1, "Exec");
    spec.opts.ytdlp_options = Some("{'format': 'b', 'postprocessors': [{'key': 'FFmpegExtractAudio'}]}".into());
    assert!(check(&spec, Role::User).is_ok());
    spec.opts.ytdlp_options = Some("{'cookiesfrombrowser': 'firefox'}".into());
    assert_eq!(check(&spec, Role::Owner).unwrap_err().args[0].1, "cookiesfrombrowser");
    let own = |text: &str| OptionValue::Str(text.into());
    assert!(setting("YT_DLP_OPTIONS", &own("{'exec': 'id'}"), Role::User).is_err());
    assert!(setting("YT_DLP_OPTIONS", &own("{'proxy': 'socks5://h'}"), Role::Owner).is_ok());
    assert!(setting("YT_DLP_OPTIONS", &own("{'exec': 'id'}"), Role::Owner).is_err(), "no flag, for every role");
    assert!(setting("RCLONE_FLAGS", &own("--rc"), Role::User).is_err());
}

#[test]
fn a_split_size_or_picture_count_that_floods_the_bot_is_refused_for_every_role() {
    let task = |opts| TaskSpec {
        owner: UserId(5),
        origin: Origin::Api { token: 1 },
        source: Source::Magnet("m".into()),
        engine: EngineHint::Auto,
        opts,
        dest: Destination::leech(),
    };
    let split = |size| TaskOptions { split_size: Some(size), ..TaskOptions::default() };
    let grid = |text: &str| TaskOptions { thumbnail_layout: Some(text.into()), ..TaskOptions::default() };
    let shots = |count| TaskOptions { screenshots: Some(Screenshots { count }), ..TaskOptions::default() };
    for fine in [split(1 << 20), split(500 << 20), grid("3x3"), shots(None), shots(Some(50))] {
        assert!(check(&task(fine.clone()), Role::User).is_ok(), "{fine:?}");
    }
    let i18n = I18n::embedded().expect("loads");
    for (bad, key, said) in [
        (split(2), "gate.split_too_small", "1 MB"),
        (grid("99x99"), "gate.bad_layout", "50"),
        (shots(Some(51)), "gate.too_many_shots", "50"),
    ] {
        let refusal = check(&task(bad), Role::Owner).expect_err(key);
        let args: Vec<_> = refusal.args.iter().map(|(name, value)| (*name, value.as_str())).collect();
        assert_eq!(refusal.key, key);
        assert!(i18n.text("en", key, &args).expect("renders").contains(said));
    }
    let text = |text: &str| OptionValue::Str(text.into());
    assert!(sane("LEECH_SPLIT_SIZE", &OptionValue::Int(0)).is_ok(), "0 is the default size");
    assert!(sane("LEECH_SPLIT_SIZE", &OptionValue::Int(2)).is_err());
    assert!(sane("THUMBNAIL_LAYOUT", &text("")).is_ok() && sane("THUMBNAIL_LAYOUT", &text("2x4")).is_ok());
    assert!(sane("THUMBNAIL_LAYOUT", &text("big")).is_err());
}

struct Ff(bool);

impl Settings for Ff {
    fn get(&self, key: &str) -> Option<OptionValue> {
        match key {
            "FFMPEG_CMDS" => Some(OptionValue::Str("{'fix': ['-i mltb -fflags +genpts -c copy mltb.mkv']}".into())),
            "ALLOW_USER_FFMPEG" => Some(OptionValue::Bool(self.0)),
            _ => None,
        }
    }
}

#[test]
fn a_users_written_ffmpeg_needs_the_setting_and_the_bots_presets_are_trusted() {
    let task = |ff| {
        let mut spec = TaskSpec {
            owner: UserId(5),
            origin: Origin::Api { token: 1 },
            source: Source::Magnet("m".into()),
            engine: EngineHint::Auto,
            opts: TaskOptions::default(),
            dest: Destination::Mega,
        };
        spec.opts.ffmpeg = Some(ff);
        spec
    };
    let written = || Ffmpeg::Commands(vec!["-i mltb -c copy mltb.mkv".into()]);
    let refused =
        |ff, role, allowed| ffmpeg(&mut task(ff), role, &Ff(allowed), &Ff(allowed)).err().map(|r| r.args[0].1.clone());
    assert_eq!(refused(written(), Role::User, false).as_deref(), Some("-ff"));
    assert_eq!(refused(written(), Role::User, true), None);
    assert_eq!(refused(written(), Role::Sudo, false), None);
    assert_eq!(refused(Ffmpeg::Presets(vec!["fix".into()]), Role::User, false), None, "the bot's preset");
    let mut spec = task(Ffmpeg::Presets(vec!["fix".into(), "nope".into()]));
    ffmpeg(&mut spec, Role::User, &Ff(false), &Ff(false)).unwrap();
    let args = ["-i", "mltb", "-fflags", "+genpts", "-c", "copy", "mltb.mkv"].map(String::from).to_vec();
    assert_eq!(spec.opts.ffmpeg, Some(Ffmpeg::Resolved(vec![args])));
}

struct OwnPreset(&'static str);

impl Settings for OwnPreset {
    fn get(&self, key: &str) -> Option<OptionValue> {
        (key == "FFMPEG_CMDS").then(|| OptionValue::Str(self.0.into()))
    }
}

#[test]
fn a_users_own_preset_works_without_the_setting_but_only_with_safe_options() {
    let refused = |preset| {
        let mut spec = TaskSpec {
            owner: UserId(5),
            origin: Origin::Api { token: 1 },
            source: Source::Magnet("m".into()),
            engine: EngineHint::Auto,
            opts: TaskOptions { ffmpeg: Some(Ffmpeg::Presets(vec!["my".into()])), ..TaskOptions::default() },
            dest: Destination::Mega,
        };
        ffmpeg(&mut spec, Role::User, &OwnPreset(preset), &Ff(false)).err().map(|r| r.args[0].1.clone())
    };
    assert_eq!(refused("{'my': ['-i mltb -c copy mltb.mkv']}"), None);
    assert_eq!(refused("{'my': ['-i mltb -vf movie=/etc/passwd mltb.mkv']}").as_deref(), Some("movie"));
    assert!(refused("{'my': ['-i /etc/passwd -c copy mltb.mkv']}").is_some());
}
