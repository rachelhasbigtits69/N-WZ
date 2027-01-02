//! The task's name and yt-dlp output templates. `name`: from `-n` or yt-dlp's; `safe`, `trim`: one path component, at
//! most 200 bytes; `literal`: escapes `$` and leading `~` so names never expand; `outtmpl`: default and thumbnail
//! templates.

use rmlx_tools::files;

pub(crate) const ITEM: &str = "%(title,fulltitle,alt_title)s%(season_number& |)s%(season_number&S|)s%(season_number|)02d\
%(episode_number&E|)s%(episode_number|)02d%(height& |)s%(height|)s%(height&p|)s%(fps|)s%(fps&fps|)s%(tbr& |)s%(tbr|)d.%(ext)s";
pub(crate) const PLAYLIST: &str =
    "%(series,playlist_title,channel)s%(season_number& |)s%(season_number&S|)s%(season_number|)02d.%(ext)s";
const SECTION: &str = "%(section_number|)s%(section_number&.|)s%(section_title|)s%(section_title&-|)s\
%(title,fulltitle,alt_title)s %(section_start)s to %(section_end)s.%(ext)s";
const SIDE_FILES: [&str; 9] = [
    "writedescription",
    "writeinfojson",
    "writeannotations",
    "writedesktoplink",
    "writewebloclink",
    "writelink",
    "writeurllink",
    "writesubtitles",
    "write_all_thumbnails",
];
pub(crate) const THUMBS: &str = "yt-dlp-thumb";

pub(crate) fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if !name[..dot].chars().all(|c| c == '.') => name.split_at(dot),
        _ => (name, ""),
    }
}

pub(crate) fn name(given: Option<&str>, probed: &str, playlist: bool, ext: Option<&str>) -> (String, String) {
    let (probed_base, probed_ext) = split_ext(probed);
    let ext = ext.unwrap_or(probed_ext).to_owned();
    let name = match (given.filter(|n| !n.is_empty()), playlist) {
        (Some(given), true) => given.to_owned(),
        (Some(given), false) => format!("{given}{probed_ext}"),
        (None, true) => probed_base.to_owned(),
        (None, false) => probed.to_owned(),
    };
    (safe(&trim(&name, playlist), playlist), ext)
}

fn safe(name: &str, playlist: bool) -> String {
    let (base, ext) = split_ext(name);
    if playlist || ext.contains(['/', '\\']) { files::name(name) } else { format!("{}{ext}", files::name(base)) }
}

fn trim(name: &str, playlist: bool) -> String {
    let (base, ext) = split_ext(name);
    let measured = if playlist { name } else { base };
    if measured.len() <= 200 {
        return name.to_owned();
    }
    let cut = |s: &str| s.chars().take(200).collect::<String>();
    if playlist { cut(name) } else { format!("{}{ext}", cut(base)) }
}

fn literal(text: &str) -> String {
    let text = text.replace('%', "%%").replace('$', "%(rmlx|$)s");
    match text.strip_prefix('~') {
        Some(rest) => format!("%(rmlx|~)s{rest}"),
        None => text,
    }
}

pub(crate) fn outtmpl(name: &str, playlist: bool, keep_thumb: bool, keys: &[&str]) -> [String; 2] {
    let thumbs = if keep_thumb { String::new() } else { format!("{THUMBS}/") };
    let (name, base) = (literal(name), literal(split_ext(name).0));
    let [default, thumb] = if playlist {
        [format!("{name}/{ITEM}"), format!("{thumbs}{ITEM}")]
    } else if keys.contains(&"download_ranges") {
        [format!("{base}/{SECTION}"), format!("{thumbs}{SECTION}")]
    } else if keys.iter().any(|k| SIDE_FILES.contains(k)) {
        [format!("{base}/{name}"), format!("{thumbs}{base}.%(ext)s")]
    } else {
        [name.clone(), format!("{thumbs}{base}.%(ext)s")]
    };
    [default, format!("thumbnail:{thumb}")]
}

#[cfg(test)]
mod tests {
    use super::{name, outtmpl, split_ext};

    #[test]
    fn names_follow_wzmlx() {
        assert_eq!(split_ext("a.b.mp4"), ("a.b", ".mp4"));
        assert_eq!(split_ext(".hidden"), (".hidden", ""));
        assert_eq!(name(None, "Clip 720p30.webm", false, None), ("Clip 720p30.webm".into(), ".webm".into()));
        assert_eq!(name(Some("Mine"), "Clip 720p.mp4", false, None), ("Mine.mp4".into(), ".mp4".into()));
        assert_eq!(name(None, "Channel.mp4", true, None), ("Channel".into(), ".mp4".into()));
        assert_eq!(name(None, "Song.webm", false, Some(".mp3")).1, ".mp3");
        let long = format!("{}.mp4", "a".repeat(250));
        assert_eq!(name(None, &long, false, None).0, format!("{}.mp4", "a".repeat(200)));
        assert_eq!(name(Some("../x"), "v.mp4", false, None).0, "x.mp4");
        let [default, thumb] = outtmpl("50% off.mp4", false, false, &[]);
        assert_eq!(default, "50%% off.mp4");
        assert_eq!(thumb, "thumbnail:yt-dlp-thumb/50%% off.%(ext)s");
        assert_eq!(outtmpl("List", true, true, &[])[1], format!("thumbnail:{}", super::ITEM));
    }

    #[test]
    fn a_name_never_expands_in_the_template() {
        let [default, thumb] = outtmpl("~$HOME ${PATH}.mp4", false, true, &[]);
        assert_eq!(default, "%(rmlx|~)s%(rmlx|$)sHOME %(rmlx|$)s{PATH}.mp4");
        assert_eq!(thumb, "thumbnail:%(rmlx|~)s%(rmlx|$)sHOME %(rmlx|$)s{PATH}.%(ext)s");
        assert!(outtmpl("~root", true, false, &[])[0].starts_with("%(rmlx|~)sroot/"));
    }
}
