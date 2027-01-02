//! Audio quality menus. `mp3`: MP3 choices; `formats`: audio formats; `levels`: quality 0 (best) to 10.

use super::{Act, Menu};

pub(crate) fn mp3(playlist: bool) -> Menu {
    let key = if playlist { "dl_ytdlp.quality.mp3s" } else { "dl_ytdlp.quality.mp3" };
    [64, 128, 320]
        .iter()
        .fold(Menu::new(key, 3), |menu, q| menu.add(format!("{q}K-mp3"), Act::Pick(format!("ba/b-mp3-{q}"))))
        .add("← Back", Act::Main)
        .add("Cancel", Act::Cancel)
}

pub(crate) fn formats(playlist: bool) -> Menu {
    let key = if playlist { "dl_ytdlp.quality.formats" } else { "dl_ytdlp.quality.format" };
    ["aac", "alac", "flac", "m4a", "opus", "vorbis", "wav"]
        .iter()
        .fold(Menu::new(key, 3), |menu, f| menu.add(*f, Act::Levels(format!("ba/b-{f}-"))))
        .footer("← Back", Act::Main)
        .footer("Cancel", Act::Cancel)
}

pub(crate) fn levels(playlist: bool, format: &str) -> Menu {
    let key = if playlist { "dl_ytdlp.quality.levels" } else { "dl_ytdlp.quality.level" };
    (0..=10)
        .fold(Menu::new(key, 5), |menu, q| menu.add(q.to_string(), Act::Pick(format!("{format}{q}"))))
        .add("← Back", Act::Formats)
        .add("Cancel", Act::Cancel)
}
