//! The `--version` line, which self-update reads back from a new binary before keeping it.

pub(crate) fn line() -> String {
    let features = [
        ("http", cfg!(feature = "http")),
        ("torrent", cfg!(feature = "torrent")),
        ("aria2", cfg!(feature = "aria2")),
        ("qbittorrent", cfg!(feature = "qbittorrent")),
        ("tg-transfer", cfg!(feature = "tg-transfer")),
        ("ytdlp", cfg!(feature = "ytdlp")),
        ("gdrive", cfg!(feature = "gdrive")),
        ("rclone", cfg!(feature = "rclone")),
        ("archive", cfg!(feature = "archive")),
        ("media", cfg!(feature = "media")),
        ("mega", cfg!(feature = "mega")),
        ("jdownloader", cfg!(feature = "jdownloader")),
        ("sabnzbd", cfg!(feature = "sabnzbd")),
        ("seedr", cfg!(feature = "seedr")),
        ("tg-clone", cfg!(feature = "tg-clone")),
        ("youtube", cfg!(feature = "youtube")),
        ("plugins", cfg!(feature = "plugins")),
        ("web", cfg!(feature = "web")),
        ("ai", cfg!(feature = "ai")),
        ("mongo", cfg!(feature = "mongo")),
        ("test-mode", cfg!(feature = "test-mode")),
    ];
    let on = features.iter().filter(|(_, on)| *on).map(|(name, _)| *name).collect::<Vec<_>>().join(", ");
    format!("rmlx {} {} ({on})", env!("CARGO_PKG_VERSION"), env!("RMLX_TARGET"))
}
