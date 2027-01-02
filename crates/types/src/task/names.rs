//! Archive names as WZML-X reads them. `is_archive`, `is_first_volume`, `is_volume`, `base_name`: classify names;
//! `excluded_extensions`, `has_extension`: filter unwanted files.

use crate::Settings;
use crate::task::options::OptionValue;

pub const ARCHIVE_EXTENSIONS: &[&str] = &[
    ".tar.bz2",
    ".tar.gz",
    ".bz2",
    ".gz",
    ".tar.xz",
    ".tar",
    ".tbz2",
    ".tgz",
    ".lzma2",
    ".zip",
    ".7z",
    ".z",
    ".rar",
    ".iso",
    ".wim",
    ".cab",
    ".apm",
    ".arj",
    ".chm",
    ".cpio",
    ".cramfs",
    ".deb",
    ".dmg",
    ".fat",
    ".hfs",
    ".lzh",
    ".lzma",
    ".mbr",
    ".msi",
    ".mslz",
    ".nsis",
    ".ntfs",
    ".rpm",
    ".squashfs",
    ".udf",
    ".vhd",
    ".xar",
    ".zst",
    ".zstd",
    ".cbz",
    ".apfs",
    ".ar",
    ".qcow",
    ".macho",
    ".exe",
    ".dll",
    ".sys",
    ".pmd",
    ".swf",
    ".swfc",
    ".simg",
    ".vdi",
    ".vhdx",
    ".vmdk",
    ".gzip",
    ".lzma86",
    ".sha256",
    ".sha512",
    ".sha224",
    ".sha384",
    ".sha1",
    ".md5",
    ".crc32",
    ".crc64",
];

fn lower(name: &str) -> String {
    name.trim().to_lowercase()
}

fn ends_with_number(name: &str, exact: Option<usize>) -> Option<&str> {
    let digits = name.len() - name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let ok = match exact {
        Some(n) => digits >= n,
        None => digits > 0,
    };
    ok.then(|| &name[..name.len() - exact.unwrap_or(digits)])
}

fn rar_part(name: &str) -> Option<&str> {
    let stem = name.strip_suffix(".rar")?;
    let digits = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    (digits.len() < stem.len() && digits.ends_with(".part")).then(|| &stem[digits.len()..])
}

fn numbered(name: &str, ext: &str) -> Option<String> {
    let rest = ends_with_number(name, None)?;
    rest.strip_suffix('.')?.ends_with(ext).then(|| name[rest.len()..].to_owned())
}

fn ones(digits: &str) -> bool {
    digits.trim_start_matches('0') == "1"
}

#[must_use]
pub fn is_archive(name: &str) -> bool {
    has_extension(name, ARCHIVE_EXTENSIONS)
}

#[must_use]
pub fn is_first_volume(name: &str) -> bool {
    let name = lower(name);
    if let Some(digits) = rar_part(&name) {
        return ones(digits);
    }
    name.ends_with(".rar")
        || numbered(&name, ".7z").is_some_and(|d| ones(&d))
        || numbered(&name, ".zip").is_some_and(|d| ones(&d))
}

#[must_use]
pub fn is_volume(name: &str) -> bool {
    let name = lower(name);
    let word_then_three =
        ends_with_number(&name, Some(3)).and_then(|rest| rest.strip_suffix('.')).is_some_and(|rest| {
            let word = rest.len() - rest.trim_end_matches(|c: char| c.is_alphanumeric() || c == '_').len();
            word > 0 && rest[..rest.len() - word].ends_with('.')
        });
    let letter_then_digits = |letter: char| {
        ends_with_number(&name, None).and_then(|rest| rest.strip_suffix(letter)).is_some_and(|rest| rest.ends_with('.'))
    };
    word_then_three
        || letter_then_digits('r')
        || letter_then_digits('z')
        || numbered(&name, ".7z").is_some()
        || numbered(&name, ".zip").is_some()
        || rar_part(&name).is_some()
}

#[must_use]
pub fn base_name(name: &str) -> Option<&str> {
    let lowered = lower(name);
    let ext = ARCHIVE_EXTENSIONS.iter().find(|ext| lowered.ends_with(*ext))?;
    let name = name.trim();
    name.get(..name.len() - ext.len())
}

#[must_use]
pub fn excluded_extensions(settings: &dyn Settings) -> Vec<String> {
    let listed = match settings.get("EXCLUDED_EXTENSIONS") {
        Some(OptionValue::Str(text)) => text,
        _ => String::new(),
    };
    let listed = listed.split_whitespace().map(|x| x.trim_start_matches('.').to_lowercase()).filter(|x| !x.is_empty());
    ["aria2".to_owned(), "!qB".to_owned()].into_iter().chain(listed).collect()
}

#[must_use]
pub fn has_extension(name: &str, exts: &[impl AsRef<str>]) -> bool {
    let name = lower(name);
    !name.is_empty() && exts.iter().map(AsRef::as_ref).any(|ext| !ext.is_empty() && name.ends_with(&ext.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{base_name, excluded_extensions, has_extension, is_archive, is_first_volume, is_volume};
    use crate::{OptionValue, Settings};

    #[test]
    fn a_lone_dot_excludes_nothing() {
        struct Listed;
        impl Settings for Listed {
            fn get(&self, _: &str) -> Option<OptionValue> {
                Some(OptionValue::Str(". .NFO".into()))
            }
        }
        let excluded = excluded_extensions(&Listed);
        assert_eq!(excluded, ["aria2", "!qB", "nfo"]);
        assert!(has_extension("a.nfo", &excluded) && has_extension("a.!QB", &excluded));
        assert!(!has_extension("a.mkv", &excluded));
    }

    #[test]
    fn each_name_gets_wzml_xs_answer() {
        let table = [
            ("a.part1.rar", true, true, true),
            ("a.part01.rar", true, true, true),
            ("a.part2.rar", true, false, true),
            ("a.rar", true, true, false),
            ("a.7z.001", false, true, true),
            ("a.zip.01", false, true, true),
            ("a.zip.002", false, false, true),
            ("a.z01", false, false, true),
            ("a.r00", false, false, true),
            ("a.mkv.001", false, false, true),
            ("a.tar.gz", true, false, false),
            ("A.ZIP", true, false, false),
            ("a.mkv", false, false, false),
        ];
        for (name, archive, first, volume) in table {
            assert_eq!((is_archive(name), is_first_volume(name), is_volume(name)), (archive, first, volume), "{name}");
        }
        assert_eq!(base_name("a.tar.gz"), Some("a"));
        assert_eq!(base_name("Movie.ZIP"), Some("Movie"));
        assert_eq!(base_name("a.mkv"), None);
    }

    proptest! {
        #[test]
        fn no_name_panics(name in "\\PC{0,24}") {
            let _ = (is_archive(&name), is_first_volume(&name), is_volume(&name), base_name(&name));
        }
    }
}
