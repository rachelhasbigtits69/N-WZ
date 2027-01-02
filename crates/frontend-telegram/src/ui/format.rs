//! Sizes, times and the progress bar: `decimal`, `bar`, `share`; `program`: an engine's own spelling.

pub(crate) use rmlx_types::readable::{size, time};

pub(crate) fn decimal(value: f64, places: usize) -> String {
    let text = format!("{value:.places$}");
    let text = text.trim_end_matches('0');
    format!("{text}{}", if text.ends_with('.') { "0" } else { "" })
}

pub(crate) fn bar(percent: f64) -> String {
    const CELLS: usize = 16;
    let full = (percent.clamp(0.0, 100.0) * CELLS as f64 / 100.0) as usize;
    format!("{}{}", "━".repeat(full), "─".repeat(CELLS - full))
}

pub(crate) fn program(engine: &str) -> String {
    match engine {
        "ytdlp" => "yt-dlp",
        "qbittorrent" => "qBittorrent",
        "jdownloader" => "JDownloader",
        "sabnzbd" => "SABnzbd",
        "mega" => "MEGA",
        other => other,
    }
    .to_owned()
}

pub(crate) fn share(part: u64, whole: u64) -> f64 {
    if whole == 0 { 0.0 } else { (part as f64 * 1000.0 / whole as f64).round() / 10.0 }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sizes_and_times_are_short_and_the_bar_fills_whole_cells() {
        use super::{bar, size, time};
        assert_eq!(
            (size(0), size(1023), size(1536), size(5 << 30)),
            ("0 B".into(), "1023 B".into(), "1.5 KB".into(), "5 GB".into())
        );
        assert_eq!(
            (time(0), time(59), time(3_661), time(90_061)),
            ("0s".into(), "59s".into(), "1h 1m".into(), "1d 1h".into())
        );
        assert_eq!(bar(0.0), "────────────────");
        assert_eq!(bar(62.4), "━━━━━━━━━───────");
        assert_eq!(bar(99.9), "━━━━━━━━━━━━━━━─");
        assert_eq!(bar(100.0), "━━━━━━━━━━━━━━━━");
    }
}
