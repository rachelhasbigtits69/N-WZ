//! The playlist quality menu: `main` offers each height, mp4 first, and audio.

use super::{Act, Menu};

const HEIGHTS: [&str; 8] = ["2160", "1440", "1080", "720", "480", "360", "240", "144"];

pub(crate) fn main() -> Menu {
    let best = Menu::new("dl_ytdlp.quality.playlist", 3).add("Best quality", Act::Pick("bv*+ba/b".into()));
    HEIGHTS
        .iter()
        .fold(best, |menu, h| {
            let under = format!("[height<=?{h}]");
            let format = format!("bv*{under}[ext=mp4]+ba[ext=m4a]/bv*{under}+ba/b{under}");
            menu.add(format!("{h}p"), Act::Pick(format))
        })
        .add("MP3", Act::Mp3)
        .add("Best audio", Act::Pick("ba/b".into()))
        .add("Other audio", Act::Formats)
        .footer("Cancel", Act::Cancel)
}
