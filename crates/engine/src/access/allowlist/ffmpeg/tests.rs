//! Tests of preset resolution and of which `-ff` options and outputs each role may use.

use rmlx_types::{OptionValue, Settings};

use super::{check, presets, resolve, split};

struct Cmds;

impl Settings for Cmds {
    fn get(&self, key: &str) -> Option<OptionValue> {
        (key == "FFMPEG_CMDS").then(|| {
            OptionValue::Str("{'sub': ['-i mltb.mkv -c copy -sn mltb.mkv'], 'aud': ['-i mltb -vn mltb.m4a']}".into())
        })
    }
}

#[test]
fn presets_resolve_in_order_and_unknown_keys_are_named() {
    let keys = ["aud".to_owned(), "nope".to_owned(), "sub".to_owned()];
    let (commands, unknown) = resolve(&keys, &presets(&Cmds));
    assert_eq!(commands, ["-i mltb -vn mltb.m4a", "-i mltb.mkv -c copy -sn mltb.mkv"]);
    assert_eq!(unknown, ["nope"]);
}

#[test]
fn every_role_reads_and_writes_only_the_tasks_file_and_a_user_only_listed_options() {
    let one = |c: &str| split(&[c.to_owned()]).unwrap().remove(0);
    let refused = |c: &str, user| check(&one(c), user).err();
    assert_eq!(refused("-i mltb.mkv -map 0 -c:v libx264 -crf 23 -vf scale=iw/2:-2 mltb.mp4", true), None);
    assert_eq!(refused("-i mltb -c:v libx265 -x265-params crf=20:aq-mode=3 mltb.mkv", true), None);
    assert_eq!(refused("-i mltb.video -vf \"subtitles=mltb.srt\" -del mltb.mkv", true), None);
    for role in [true, false] {
        assert_eq!(refused("-i http://x/a.mkv mltb.mkv", role).as_deref(), Some("http://x/a.mkv"));
        assert_eq!(refused("-i mltb -vf movie=/etc/passwd mltb.mkv", role).as_deref(), Some("movie"));
        assert_eq!(refused("-i mltb -c copy /tmp/out.mkv", role).as_deref(), Some("/tmp/out.mkv"));
        assert_eq!(refused("-i mltb -vf subtitles=/etc/x.srt mltb.mkv", role).as_deref(), Some("subtitles"));
        assert_eq!(refused("-i mltb -filter_script x mltb.mkv", role).as_deref(), Some("-filter_script"));
        assert_eq!(refused("-c copy mltb.mkv", role).as_deref(), Some("-i"));
        assert_eq!(refused("-i mltb -vf subtitles=mltb.srt:f=/etc/x mltb.mkv", role).as_deref(), Some("subtitles"));
        assert_eq!(refused("-i mltb -vf subtitles=mltb.srt:fontsdir=x mltb.mkv", role).as_deref(), Some("subtitles"));
        assert_eq!(refused("-i mltb -vf deshake=filename=x.log mltb.mkv", role).as_deref(), Some("deshake"));
        let kdtree = "-i mltb -vf paletteuse=bayer:2:rectangle:0:128:/tmp/k.dot mltb.gif";
        assert_eq!(refused(kdtree, role).as_deref(), Some("paletteuse"));
        let csv = "-i mltb -c:v libx265 -x265-params csv=/data/x.csv mltb.mkv";
        assert_eq!(refused(csv, role).as_deref(), Some("-x265-params csv=/data/x.csv"));
    }
    assert_eq!(refused("-i mltb -fflags +genpts mltb.mkv", true).as_deref(), Some("-fflags"));
    assert_eq!(refused("-i mltb -fflags +genpts mltb.mkv", false), None);
    assert_eq!(refused("-i mltb -vf geq=lum=1 mltb.mkv", true).as_deref(), Some("geq"));
    assert_eq!(refused("-f concat -i mltb.txt mltb.mkv", false).as_deref(), Some("-f concat"));
}

#[test]
fn quotes_and_escapes_in_a_filter_graph_hide_no_path() {
    let graph = |graph: &str, user| {
        let args = ["-i", "mltb", "-vf", graph, "mltb.mkv"].map(str::to_owned);
        check(&args, user).err()
    };
    for user in [true, false] {
        for hidden in [
            "subtitles=original_size='[':filename=/etc/x.srt",
            "subtitles=mltb.srt:force_style='a,b':fontsdir=x",
            r"subtitles=force_style=a\[b:filename=/etc/x.srt",
            r"subtitles='x,null=/../../etc/x.srt'",
            "['];null=x[']subtitles=/etc/x.srt",
        ] {
            assert_eq!(graph(hidden, user).as_deref(), Some("subtitles"), "{hidden}");
        }
        assert_eq!(graph("mo'vi'e=/etc/passwd", user).as_deref(), Some("movie"));
        assert_eq!(graph(r"loudnorm=stats\_file=x", user).as_deref(), Some("loudnorm"));
        assert_eq!(graph("[0:v]scale=2:2[a];[a]subtitles=mltb.srt:force_style='Fontsize=20,Bold=1'[out]", user), None);
        assert_eq!(graph("select='between(t,1,2)+between(t,3,4)',setpts=N/FRAME_RATE/TB", user), None);
    }
}

#[test]
fn an_output_after_a_boolean_option_is_still_checked() {
    let one = |c: &str| split(&[c.to_owned()]).unwrap().remove(0);
    let refused = |c: &str| check(&one(c), false).err();
    assert_eq!(refused("-i mltb -xerror /tmp/x.mkv mltb.mkv").as_deref(), Some("/tmp/x.mkv"));
    assert_eq!(refused("-i mltb -noautorotate C:/x.mkv mltb.mkv").as_deref(), Some("C:/x.mkv"));
    assert_eq!(refused("-i mltb -copyinkf:v:0 ../x.mkv mltb.mkv").as_deref(), Some("../x.mkv"));
    assert_eq!(refused("-i mltb -nostats -stats_period 5 -re mltb.mkv"), None);
}
