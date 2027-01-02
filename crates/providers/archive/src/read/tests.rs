//! Tests the built-in reader: formats, path and link refusals, byte limit, renaming, passwords and cancellation.

use std::fs::{self, File};
use std::io::Write;

use rmlx_testkit::Env;
use rmlx_types::{Accept, ExtractJob, Extractor, FileEntry, FileKind, FileSet, Secret, TaskError};
use tar::{Builder, EntryType, Header};

use crate::BuiltIn;
use crate::testing::{Lock, listing, write, zip};

fn job(archive: &str, limit: Option<u64>, password: Option<&str>) -> ExtractJob {
    let archive = FileEntry::new(archive, 0, FileKind::Archive);
    ExtractJob { archive, into: "out".into(), password: password.map(Secret::new), limit }
}

fn key(result: Result<FileSet, TaskError>) -> String {
    match result {
        Err(TaskError::Failed { key, .. }) => key,
        other => format!("{other:?}"),
    }
}

#[test]
fn it_takes_the_built_in_formats_only() {
    let takes = |name: &str| BuiltIn.handles(&FileEntry::new(name, 0, FileKind::Archive)) != Accept::No;
    for name in ["a.zip", "A.ZIP", "a.7z", "a.tar.gz", "a.tgz", "a.tar.zst", "a.gz", "a.zip.001", "a.7z.01"] {
        assert!(takes(name), "{name}");
    }
    for name in ["a.rar", "a.part1.rar", "a.zip.002", "a.iso", "a.mkv"] {
        assert!(!takes(name), "{name}");
    }
}

#[tokio::test]
async fn a_path_out_of_the_folder_refuses_the_archive() {
    let env = Env::start().await.unwrap();
    zip(&env.folder().join("evil.zip"), &[("ok.txt", b"ok"), ("../x", b"x")], Lock::None, "");
    assert_eq!(key(BuiltIn.extract(&job("evil.zip", None, None), &env.ctx()).await), "archive.unsafe");
    assert!(!env.folder().parent().unwrap().join("x").exists());
    assert_eq!(listing(&env.folder()), ["evil.zip"]);
}

#[tokio::test]
async fn a_symlink_refuses_the_archive_and_what_was_written_goes() {
    let env = Env::start().await.unwrap();
    let mut tar = Builder::new(File::create(env.folder().join("l.tar")).unwrap());
    let mut header = Header::new_gnu();
    header.set_size(2);
    tar.append_data(&mut header, "f.txt", &b"ok"[..]).unwrap();
    let mut link = Header::new_gnu();
    link.set_entry_type(EntryType::Symlink);
    link.set_size(0);
    tar.append_link(&mut link, "l", "../../outside").unwrap();
    tar.into_inner().unwrap().flush().unwrap();
    assert_eq!(key(BuiltIn.extract(&job("l.tar", None, None), &env.ctx()).await), "archive.unsafe");
    assert_eq!(listing(&env.folder()), ["l.tar"]);
}

#[tokio::test]
async fn extraction_stops_at_the_limit() {
    let env = Env::start().await.unwrap();
    zip(&env.folder().join("bomb.zip"), &[("zeros", &vec![0; 100 << 20])], Lock::None, "");
    assert_eq!(key(BuiltIn.extract(&job("bomb.zip", Some(10 << 20), None), &env.ctx()).await), "archive.limit");
    assert_eq!(listing(&env.folder()), ["bomb.zip"]);
}

#[tokio::test]
async fn an_existing_name_is_moved_aside_as_7z_aot_does() {
    let env = Env::start().await.unwrap();
    write(&env.folder().join("out/a.txt"), b"old");
    zip(&env.folder().join("a.zip"), &[("a.txt", b"new"), ("d/b.txt", b"b")], Lock::None, "");
    let made = BuiltIn.extract(&job("a.zip", None, None), &env.ctx()).await.unwrap();
    assert_eq!(made.files.len(), 2);
    assert_eq!(fs::read(env.folder().join("out/a.txt")).unwrap(), b"new");
    assert_eq!(fs::read(env.folder().join("out/a_1.txt")).unwrap(), b"old");
    assert_eq!(listing(&env.folder()), ["a.zip", "out/a.txt", "out/a_1.txt", "out/d/b.txt"]);
}

#[tokio::test]
async fn passwords_round_trip_for_zip_and_7z() {
    let env = Env::start().await.unwrap();
    let ctx = env.ctx();
    zip(&env.folder().join("crypto.zip"), &[("c.txt", b"c")], Lock::ZipCrypto, "pw");
    zip(&env.folder().join("aes.zip"), &[("a.txt", b"a")], Lock::Aes, "pw");
    write(&env.folder().join("src/s.txt"), &b"seven".repeat(50_000));
    let seven = env.folder().join("s.7z");
    sevenz_rust2::compress_to_path_encrypted(env.folder().join("src"), &seven, "pw".into()).unwrap();
    for archive in ["crypto.zip", "aes.zip", "s.7z"] {
        assert_eq!(key(BuiltIn.extract(&job(archive, None, None), &ctx).await), "archive.password", "{archive}");
        assert_eq!(key(BuiltIn.extract(&job(archive, None, Some("no")), &ctx).await), "archive.password", "{archive}");
        BuiltIn.extract(&job(archive, None, Some("pw")), &ctx).await.unwrap();
    }
    assert_eq!(fs::read(env.folder().join("out/s.txt")).unwrap(), b"seven".repeat(50_000));

    let bytes = fs::read(&seven).unwrap();
    let third = bytes.len() / 3 + 1;
    for (i, chunk) in bytes.chunks(third).enumerate() {
        fs::write(env.folder().join(format!("v.7z.{:03}", i + 1)), chunk).unwrap();
    }
    let into = ExtractJob { into: "vol".into(), ..job("v.7z.001", None, Some("pw")) };
    BuiltIn.extract(&into, &ctx).await.unwrap();
    assert_eq!(fs::read(env.folder().join("vol/s.txt")).unwrap(), b"seven".repeat(50_000));
}

#[tokio::test]
async fn tar_gz_and_single_files_extract() {
    let env = Env::start().await.unwrap();
    let gz = flate2::write::GzEncoder::new(File::create(env.folder().join("t.tar.gz")).unwrap(), Default::default());
    let mut tar = Builder::new(gz);
    let mut header = Header::new_gnu();
    header.set_size(3);
    tar.append_data(&mut header, "dir/x.txt", &b"xyz"[..]).unwrap();
    tar.into_inner().unwrap().finish().unwrap();
    let mut single =
        flate2::write::GzEncoder::new(File::create(env.folder().join("note.txt.gz")).unwrap(), Default::default());
    single.write_all(b"note").unwrap();
    single.finish().unwrap();
    BuiltIn.extract(&job("t.tar.gz", None, None), &env.ctx()).await.unwrap();
    BuiltIn.extract(&job("note.txt.gz", None, None), &env.ctx()).await.unwrap();
    assert_eq!(fs::read(env.folder().join("out/dir/x.txt")).unwrap(), b"xyz");
    assert_eq!(fs::read(env.folder().join("out/note.txt")).unwrap(), b"note");
}

fn big(env: &Env) -> FileEntry {
    zip(&env.folder().join("a.zip"), &[("big.bin", &vec![1; 32 << 20])], Lock::None, "");
    FileEntry::new("a.zip", 0, FileKind::Archive)
}

rmlx_testkit::extractor_contract!(|_| BuiltIn, big);
