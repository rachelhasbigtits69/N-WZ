//! File kind checks made before ffprobe runs. `archive_like`: archives, volumes and parts, never probed; `text`: UTF-8
//! without NUL bytes in the first 8 KiB.

use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use rmlx_types::names;

static PART: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r".+(\.|_)(rar|7z|zip|bin)(\.0*\d+)?$").ok());

pub(super) fn archive_like(path: &Path) -> bool {
    let path = path.to_string_lossy();
    names::is_archive(&path) || names::is_volume(&path) || PART.as_ref().is_some_and(|re| re.is_match(&path))
}

pub(super) fn text(path: &Path) -> bool {
    let mut head = Vec::with_capacity(8192);
    let read = std::fs::File::open(path).and_then(|f| f.take(8192).read_to_end(&mut head));
    if read.is_err() || head.is_empty() || head.contains(&0) {
        return false;
    }
    match std::str::from_utf8(&head) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::archive_like;

    #[test]
    fn archives_volumes_and_parts_are_not_media() {
        for name in ["a.ZIP", "a.mkv.001", "a.r00", "a.part2.rar", "a.7z.002", "a_bin", "a.bin.01", "dir/a.tar.gz"] {
            assert!(archive_like(Path::new(name)), "{name}");
        }
        for name in ["a.mkv", "a.mp3", "a.Bin", "a.png", "zip.mkv"] {
            assert!(!archive_like(Path::new(name)), "{name}");
        }
    }
}
