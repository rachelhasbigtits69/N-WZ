//! Tests that unsafe plugin archives are refused, leaving nothing, and a plugin archive unpacks in place.

use std::io::{Cursor, Write};

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::*;

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(body).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn tar_with(kind: EntryType) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(kind);
    header.set_size(0);
    header.set_link_name("../../config.toml").unwrap();
    tar.append_data(&mut header, "plugin.toml", io::empty()).unwrap();
    tar.into_inner().unwrap()
}

fn refusal(bytes: &[u8]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("out");
    let error = unpack(bytes, &into).unwrap_err();
    assert!(!into.exists(), "a refused archive left files");
    assert!(matches!(error, Error::Refused(_)), "{error}");
    error.to_string()
}

#[test]
fn each_unsafe_archive_is_refused_naming_its_rule() {
    assert!(refusal(&zip_of(&[("ok.txt", b"1"), ("../evil.txt", b"2")])).contains("escapes the target folder"));
    assert!(refusal(&zip_of(&[("/etc/evil", b"1")])).contains("absolute path"));
    assert!(refusal(&zip_of(&[("C:\\evil", b"1")])).contains("drive letter"));
    assert!(refusal(&tar_with(EntryType::Symlink)).contains("contains a link"));
    assert!(refusal(&tar_with(EntryType::Link)).contains("contains a link"));

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.add_symlink("plugin.wasm", "../../config.toml", SimpleFileOptions::default()).unwrap();
    assert!(refusal(&zip.finish().unwrap().into_inner()).contains("symlink"));

    let names: Vec<String> = (0..=MAX_ENTRIES).map(|i| format!("{i}.txt")).collect();
    let many: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b""[..])).collect();
    assert!(refusal(&zip_of(&many)).contains("513 entries"));

    let bomb = zip_of(&[("zeros", &vec![0; 49 * 1024 * 1024])]);
    assert!(bomb.len() < 1024 * 1024);
    assert!(refusal(&bomb).contains("unpacks to more than"));

    assert!(refusal(b"just text").contains("not a zip or tar"));
}

#[test]
fn a_plugin_archive_unpacks_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), Default::default()));
    let mut header = tar::Header::new_gnu();
    header.set_size(4);
    tar.append_data(&mut header, "echo/plugin.toml", &b"name"[..]).unwrap();
    let gz = tar.into_inner().unwrap().finish().unwrap();
    unpack(&gz, &dir.path().join("out")).unwrap();
    assert_eq!(fs::read(dir.path().join("out/echo/plugin.toml")).unwrap(), b"name");
}
