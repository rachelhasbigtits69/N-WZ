//! Tests of upload names and captions: prefix, suffix, template filling, long-name cutting and escaping.

use rmlx_telegram::markup;
use rmlx_types::{OptionValue, Settings};
use vaegram::types::Text;

use super::{Style, Values, html, name};

fn style(prefix: &str, suffix: &str, template: &str) -> Style {
    Style { prefix: prefix.into(), suffix: suffix.into(), template: template.into(), font: None }
}

#[test]
fn prefix_and_suffix_go_on_the_name_and_the_caption() {
    let tagged = style(r"<b>[RMLX]</b>\s", r"\s<i>-x</i>", "");
    assert_eq!(name(&tagged, "a.mkv"), "[RMLX] a -x.mkv");
    assert_eq!(html(&tagged, "a.mkv", &Values::default()), "<b>[RMLX]</b> a <i>-x</i>.mkv");
    assert_eq!(name(&style("[RMLX] ", "", ""), "[RMLX] a.mkv"), "[RMLX] a.mkv", "never prefixed twice");
}

#[test]
fn the_template_fills_every_key_and_makes_its_replacements() {
    let values = Values {
        size: "1.00MB".into(),
        duration: "1m5s".into(),
        quality: "1080p".into(),
        languages: "eng, hin".into(),
        subtitles: "eng".into(),
        md5_hash: "d41d8c".into(),
        mime_type: "video/x-matroska".into(),
        prefilename: "old.mkv".into(),
        precaption: "a & b".into(),
    };
    let every = concat!(
        r"{FileName} \| {size} {duration} {quality} {languages} {subtitles} {md5_hash} {mime_type} ",
        r"{prefilename} {precaption} \{x\} {{y}} {unknown}"
    );
    assert_eq!(
        html(&style("", "", every), "a.mkv", &values),
        concat!(
            "a.mkv | 1.00MB 1m5s 1080p eng, hin eng d41d8c video/x-matroska old.mkv a &amp; b {x} {y} ",
            "{unknown}"
        )
    );
    let replaced = style("", "", r"{filename}\s{filename}|mkv:mp4:1|.mp4");
    assert_eq!(html(&replaced, "a.mkv", &values), "a a.mkv");
}

#[test]
fn a_long_name_is_cut_to_64_characters_keeping_its_extension() {
    let plain = Style::default();
    let volume = format!("{}.mkv.001", "y".repeat(82));
    assert_eq!(name(&plain, &volume), format!("{}.mkv.001", "y".repeat(56)));
    let rar = format!("{}.part001.rar", "x".repeat(78));
    assert_eq!(name(&plain, &rar), format!("{}.rar", "x".repeat(60)));
    let suffixed = format!("{}.7z.001", "z".repeat(70));
    assert_eq!(name(&style("", "-s", ""), &suffixed), format!("{}-s.7z.001", "z".repeat(55)));
}

struct Font;

impl Settings for Font {
    fn get(&self, key: &str) -> Option<OptionValue> {
        (key == "LEECH_FONT").then(|| OptionValue::Str("code".into()))
    }
}

#[test]
fn names_stay_text_and_the_users_font_wraps_them() {
    let caption: Text = markup::read(&html(&Style::default(), "<a href=x>.mkv", &Values::default()));
    assert_eq!((caption.as_str(), caption.entities().len()), ("<a href=x>.mkv", 0));
    let code: Text = markup::read(&html(&Style::of(&Font), "a.mkv", &Values::default()));
    assert_eq!(code.to_html(), "<code>a.mkv</code>");
}
