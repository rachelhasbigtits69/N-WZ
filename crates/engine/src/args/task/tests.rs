//! Tests how every flag maps to task options and that bad values are refused by name.

use std::collections::HashSet;

use rmlx_types::{
    Archive, BasicAuth, BulkRange, ChatRef, Destination, EngineHint, Ffmpeg, SampleVideo, Screenshots, Secret, Seed,
    TaskOptions, TgTarget, Transmission, UploadAs,
};

use super::{BadFlag, Mapped};
use crate::args::{FLAGS, parse};

type Mapping = (&'static str, &'static str, bool, fn(&mut Mapped));

const GIB: u64 = 1 << 30;
const TOPIC: ChatRef = ChatRef { chat: -1001, thread: Some(7) };

const MAPPINGS: &[Mapping] = &[
    ("-s", "x -s", false, |m| m.opts.select = true),
    ("-j", "x -j", false, |m| m.opts.join = true),
    ("-f", "x -f", false, |m| m.opts.force.run = true),
    ("-fd", "x -fd", false, |m| m.opts.force.download = true),
    ("-fu", "x -fu", false, |m| m.opts.force.upload = true),
    ("-hl", "x -bt -hl -ut", true, |m| m.opts.transmission = Some(Transmission::Hybrid)),
    ("-ut", "x -bt -ut", true, |m| m.opts.transmission = Some(Transmission::User)),
    ("-bt", "x -bt -up u:-1001|7", true, |m| {
        m.opts.transmission = Some(Transmission::Bot);
        m.dest = Destination::Telegram { chat: None, copy: Some(TgTarget::Chat(TOPIC)), pm: None };
    }),
    ("-doc", "x -med -doc", true, |m| m.opts.upload_as = Some(UploadAs::Document)),
    ("-med", "x -med", true, |m| m.opts.upload_as = Some(UploadAs::Media)),
    ("-yt", "x -yt -up remote:dir", false, |m| m.dest = Destination::YouTube),
    ("-ad", "x -ad", false, |m| m.opts.debrid = true),
    ("-rd", "x -rd", false, |m| m.opts.real_debrid = true),
    ("-b", "x -b", false, |m| m.opts.bulk = Some(BulkRange::default())),
    ("-b", "x -b 2:3", false, |m| m.opts.bulk = Some(BulkRange { start: Some(2), end: Some(3) })),
    ("-b", "x -b :5 -z", false, |m| {
        m.opts.bulk = Some(BulkRange { start: None, end: Some(5) });
        m.opts.compress = Some(Archive::default());
    }),
    ("-e", "x -e", false, |m| m.opts.extract = Some(Archive::default())),
    ("-e", "x -e pw", false, |m| m.opts.extract = Some(Archive { password: Some(Secret::new("pw")) })),
    ("-e", "x -e ", false, |_| {}),
    ("-z", "-z http://x", false, |m| m.opts.compress = Some(Archive { password: Some(Secret::new("http://x")) })),
    ("-d", "x -d", false, |m| m.opts.seed = Some(Seed::default())),
    ("-d", "x -d 0.5:60", false, |m| m.opts.seed = Some(Seed { ratio: Some(0.5), minutes: Some(60) })),
    ("-d", "x -d :30", false, |m| m.opts.seed = Some(Seed { ratio: None, minutes: Some(30) })),
    ("-sv", "x -sv", false, |m| m.opts.sample_video = Some(SampleVideo::default())),
    ("-sv", "x -sv 30:5", false, |m| {
        m.opts.sample_video = Some(SampleVideo { seconds: Some(30), part_seconds: Some(5) });
    }),
    ("-ss", "x -ss 4", false, |m| m.opts.screenshots = Some(Screenshots { count: Some(4) })),
    ("-stream", "x -stream", true, |m| m.opts.stream = Some(1)),
    ("-stream", "x -stream 3", true, |m| m.opts.stream = Some(3)),
    ("-seedr", "x -seedr", false, |m| m.engine = EngineHint::Named("seedr".into())),
    ("-i", "x -i 3", false, |m| m.opts.multi = 3),
    ("-i", "x -i three", false, |_| {}),
    ("-i", "x -i -2", false, |_| {}),
    ("-sp", "x -sp 2g", true, |m| m.opts.split_size = Some(2 * GIB)),
    ("-sp", "x -sp 1.5gb", true, |m| m.opts.split_size = Some(3 * GIB / 2)),
    ("-sp", "x -sp 500mb", true, |m| m.opts.split_size = Some(500 << 20)),
    ("-sp", "x -sp 4000000000", true, |m| m.opts.split_size = Some(4_000_000_000)),
    ("-sp", "x -sp abc", true, |_| {}),
    ("-n", "x -n new name", false, |m| m.opts.name = Some("new name".into())),
    ("-m", "x -m dir/", false, |m| m.opts.folder = Some("dir".into())),
    ("-meta", "x -meta title=a", false, |m| m.opts.metadata = Some("title=a".into())),
    ("-up", "x -up remote:dir/", false, |m| m.dest = Destination::Rclone { path: Some("remote:dir".into()) }),
    ("-up", "x -up mrcc:main:dump", false, |m| m.dest = Destination::Rclone { path: Some("mrcc:main:dump".into()) }),
    ("-up", "x -up rc", false, |m| m.dest = Destination::Rclone { path: None }),
    ("-up", "x -up gdl", false, |m| m.dest = Destination::Named("gdl".into())),
    ("-up", "x -up rcl", false, |m| m.dest = Destination::Named("rcl".into())),
    ("-up", "x -up mydrive", false, |m| m.dest = Destination::Named("mydrive".into())),
    ("-up", "x -up mtp:0AbCdEfGhIjKlMnOpQr", false, |m| {
        m.dest = Destination::GDrive { id: Some("mtp:0AbCdEfGhIjKlMnOpQr".into()), index: None };
    }),
    ("-up", "x -up mega", false, |m| m.dest = Destination::Mega),
    ("-up", "x -up h:-1001|7", true, |m| {
        m.opts.transmission = Some(Transmission::Hybrid);
        m.dest = Destination::Telegram { chat: None, copy: Some(TgTarget::Chat(TOPIC)), pm: None };
    }),
    ("-up", "x -up h:@chan", true, |m| {
        m.opts.transmission = Some(Transmission::Hybrid);
        let copy = TgTarget::Username { name: "chan".into(), thread: None };
        m.dest = Destination::Telegram { chat: None, copy: Some(copy), pm: None };
    }),
    ("-ud", "x -ud -1001|7", true, |m| {
        m.dest = Destination::Telegram { chat: Some(TgTarget::Chat(TOPIC)), copy: None, pm: None };
    }),
    ("-ud", "x -ud -1001|7 -up b:pm", true, |m| {
        m.opts.transmission = Some(Transmission::Bot);
        m.dest = Destination::Telegram { chat: Some(TgTarget::Chat(TOPIC)), copy: Some(TgTarget::Pm), pm: None };
    }),
    ("-ud", "x -ud films", true, |m| {
        m.dest = Destination::Telegram { chat: Some(TgTarget::Named("films".into())), copy: None, pm: None };
    }),
    ("-gc", "x -gc Movies", false, |m| m.opts.category = Some("Movies".into())),
    ("-opt", r#"x -opt {"format": "bv*+ba", "playlist_items": "1:3"}"#, false, |m| {
        m.opts.ytdlp_options = Some(r#"{"format": "bv*+ba", "playlist_items": "1:3"}"#.into());
    }),
    ("-rcf", "x -rcf --buffer-size:8M", false, |m| m.opts.rclone_flags = Some("--buffer-size:8M".into())),
    ("-au", "x -au me", false, |m| m.opts.auth = Some(BasicAuth { user: Some("me".into()), password: None })),
    ("-ap", "x -ap pass word", false, |m| {
        m.opts.auth = Some(BasicAuth { user: None, password: Some(Secret::new("pass word")) });
    }),
    ("-h", "x -h key: value key1: a b", false, |m| {
        m.opts.headers = vec![("key".into(), Secret::new("value")), ("key1".into(), Secret::new("a b"))];
    }),
    ("-t", "x -t none", true, |m| m.opts.thumbnail = Some("none".into())),
    ("-ca", "x -ca mp3", false, |m| m.opts.convert_audio = Some("mp3".into())),
    ("-cv", "x -cv mp4", false, |m| m.opts.convert_video = Some("mp4".into())),
    ("-ns", "x -ns a:b|c:d", false, |m| m.opts.name_swap = Some("a:b|c:d".into())),
    ("-tl", "x -tl 2x2", true, |m| m.opts.thumbnail_layout = Some("2x2".into())),
    ("-ff", "x -ff sub -ff audio -ff sub", false, |m| {
        m.opts.ffmpeg = Some(Ffmpeg::Presets(vec!["sub".into(), "audio".into()]));
    }),
    ("-ff", "x -ff sub -ff [\"-i a -c copy b\", 'c\\'d',]", false, |m| {
        m.opts.ffmpeg = Some(Ffmpeg::Commands(vec!["-i a -c copy b".into(), "c'd".into()]));
    }),
];

const BAD: &[(&str, &str, bool)] = &[
    ("-opt", "x -opt __import__('os')", false),
    ("-sv", "x -sv a:4", false),
    ("-sv", "x -sv 30:", false),
    ("-ss", "x -ss many", false),
    ("-d", "x -d fast:60", false),
    ("-d", "x -d 1:soon", false),
    ("-b", "x -b a:3", false),
    ("-sp", "x -sp 2xg", true),
    ("-sp", "x -sp big", true),
    ("-up", "x -up b:", true),
    ("-up", "x -up @", true),
    ("-h", "x -h value", false),
    ("-ff", "x -ff [a]", false),
    ("-ff", "x -ff [\"a\"] -ff b", false),
];

fn none(leech: bool) -> Mapped {
    let dest = if leech { Destination::leech() } else { Destination::GDrive { id: None, index: None } };
    Mapped { opts: TaskOptions::default(), dest, engine: EngineHint::Auto }
}

#[test]
fn every_flag_maps_to_the_task() {
    let covered: HashSet<&str> = MAPPINGS.iter().map(|m| m.0).collect();
    let missing: Vec<&str> = FLAGS.iter().map(|f| f.0).filter(|f| *f != "link" && !covered.contains(f)).collect();
    assert!(missing.is_empty(), "no mapping case for {missing:?}");
    for &(_, text, leech, change) in MAPPINGS {
        let mut expected = none(leech);
        change(&mut expected);
        assert_eq!(parse(text).task(leech), Ok(expected), "{text:?}");
    }
    assert_eq!(parse("x").task(true), Ok(none(true)));
}

#[test]
fn a_bad_value_is_refused_naming_its_flag() {
    for &(flag, text, leech) in BAD {
        assert_eq!(parse(text).task(leech), Err(BadFlag { flag }), "{text:?}");
    }
    let i18n = crate::config::i18n::I18n::embedded().unwrap();
    assert_eq!(
        i18n.text("en", BadFlag::KEY, &[("flag", "-sp")]).unwrap(),
        "The value of -sp can't be used. Check it and send the command again."
    );
}
