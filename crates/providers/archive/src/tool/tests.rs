//! Tests 7z argument lists, stdin passwords, rar fixtures, link refusal and the written-bytes limit.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;

use rmlx_testkit::Env;
use rmlx_types::{
    ArchiveFormat, CompressJob, Compressor, ExtractJob, Extractor, FileEntry, FileKind, FileSet, Secret, TaskError,
};

use super::{SevenZ, compress, extract};
use crate::BuiltIn;
use crate::testing::{Lock, listing, seven_zip, write, zip};

fn strings(args: Vec<OsString>) -> Vec<String> {
    args.into_iter().map(|a| a.to_string_lossy().into_owned()).collect()
}

#[test]
fn argument_lists_match_wzml_x_without_the_password() {
    assert_eq!(
        strings(extract::args("/t/a.rar".into(), "/t/a".into())),
        ["x", "/t/a.rar", "-o/t/a", "-aot", "-xr!@PaxHeader", "-bsp1", "-bse1", "-bb3"]
    );
    assert_eq!(
        strings(compress::args(Some(2_097_152_000), true, "/t/d.zip".into(), "/t/d".into())),
        ["-v2097152000b", "a", "-mx=0", "-mmt=on", "-p", "/t/d.zip", "/t/d", "-bsp1", "-bse1", "-bb3"]
    );
    assert_eq!(
        strings(compress::args(None, false, "/t/d.zip".into(), "/t/d".into())),
        ["a", "-mx=0", "-mmt=on", "/t/d.zip", "/t/d", "-bsp1", "-bse1", "-bb3"]
    );
}

fn job(archive: &str, into: &str, password: Option<&str>) -> ExtractJob {
    let archive = FileEntry::new(archive, 0, FileKind::Archive);
    ExtractJob { archive, into: into.into(), password: password.map(Secret::new), limit: None }
}

fn key(result: Result<FileSet, TaskError>) -> String {
    match result {
        Err(TaskError::Failed { key, .. }) => key,
        other => format!("{other:?}"),
    }
}

#[tokio::test]
async fn the_tool_reads_the_password_on_stdin_and_matches_the_built_in_reader() {
    let Some(program) = seven_zip() else { return };
    let (env, tool) = (Env::start().await.unwrap(), SevenZ::at(Some(program)));
    let ctx = env.ctx();
    let entries: [(&str, &[u8]); 2] = [("a.txt", b"a"), ("d/b.txt", b"bb")];
    zip(&env.folder().join("p.zip"), &entries, Lock::ZipCrypto, "pw");
    assert_eq!(key(tool.extract(&job("p.zip", "none", None), &ctx).await), "archive.password");
    assert_eq!(key(tool.extract(&job("p.zip", "wrong", Some("no")), &ctx).await), "archive.password");
    tool.extract(&job("p.zip", "tool", Some("pw")), &ctx).await.unwrap();
    BuiltIn.extract(&job("p.zip", "built", Some("pw")), &ctx).await.unwrap();
    assert_eq!(listing(&env.folder().join("tool")), listing(&env.folder().join("built")));
    assert!(ctx.progress.snapshot().detail.engine.starts_with("7z v"));

    write(&env.folder().join("src/big.bin"), &vec![7; 300_000]);
    let compress = CompressJob {
        files: FileSet::default(),
        source: "src".into(),
        output: "src.zip".into(),
        format: ArchiveFormat::Zip,
        password: Some(Secret::new("pw")),
        volume_size: Some(100_000),
    };
    let made = tool.compress(compress, &ctx).await.unwrap();
    assert_eq!(made.files.len(), 4);
    BuiltIn.extract(&job("src.zip.001", "back", Some("pw")), &ctx).await.unwrap();
    assert_eq!(fs::read(env.folder().join("back/src/big.bin")).unwrap(), vec![7; 300_000]);
}

#[tokio::test]
async fn the_tool_extracts_the_libarchive_rar_fixtures() {
    let Some(program) = seven_zip() else { return };
    let (env, tool) = (Env::start().await.unwrap(), SevenZ::at(Some(program)));
    let ctx = env.ctx();
    let rar3 = include_bytes!("../../tests/fixtures/rar/test_read_format_rar.rar");
    write(&env.folder().join("test_read_format_rar.rar"), rar3);
    match tool.extract(&job("test_read_format_rar.rar", "out", None), &ctx).await {
        Ok(_) => {
            assert_eq!(listing(&env.folder().join("out")), ["test.txt", "testdir/test.txt", "testlink"]);
            assert_eq!(fs::read(env.folder().join("out/test.txt")).unwrap(), b"test text document\r\n");
            assert_eq!(fs::read(env.folder().join("out/testlink")).unwrap(), b"test.txt");
        }
        refused => {
            assert_eq!(key(refused), "archive.unsafe");
            assert_eq!(listing(&env.folder()), ["test_read_format_rar.rar"]);
        }
    }
    let rar5 = include_bytes!("../../tests/fixtures/rar/test_read_format_rar5_compressed.rar");
    write(&env.folder().join("test_read_format_rar5_compressed.rar"), rar5);
    tool.extract(&job("test_read_format_rar5_compressed.rar", "out5", None), &ctx).await.unwrap();
    assert_eq!(listing(&env.folder().join("out5")), ["test.bin"]);
    let pattern: Vec<u8> = (1..=300u32)
        .map(|k| (k as i64 * k as i64 - 3 * k as i64 + 1).max(0) as u32)
        .flat_map(u32::to_le_bytes)
        .collect();
    assert_eq!(fs::read(env.folder().join("out5/test.bin")).unwrap(), pattern);
}

#[tokio::test]
async fn the_tool_refuses_a_listed_link() {
    let Some(program) = seven_zip() else { return };
    let env = Env::start().await.unwrap();
    let mut tar = tar::Builder::new(File::create(env.folder().join("l.tar")).unwrap());
    let mut link = tar::Header::new_gnu();
    link.set_entry_type(tar::EntryType::Symlink);
    link.set_size(0);
    tar.append_link(&mut link, "l", "/etc/passwd").unwrap();
    tar.into_inner().unwrap().flush().unwrap();
    let refused = SevenZ::at(Some(program)).extract(&job("l.tar", "out", None), &env.ctx()).await;
    assert_eq!(key(refused), "archive.unsafe");
    assert_eq!(listing(&env.folder()), ["l.tar"]);
}

#[tokio::test]
async fn the_tool_counts_what_it_writes_not_what_was_listed() {
    let Some(program) = seven_zip() else { return };
    let env = Env::start().await.unwrap();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(&vec![0; 8 << 20]).unwrap();
    let mut gz = gz.finish().unwrap();
    let at = gz.len() - 4;
    gz[at..].copy_from_slice(&1u32.to_le_bytes());
    fs::write(env.folder().join("a.bin.gz"), gz).unwrap();
    let job = ExtractJob { limit: Some(1 << 20), ..job("a.bin.gz", "out", None) };
    let refused = SevenZ::at(Some(program)).extract(&job, &env.ctx()).await;
    assert_eq!(key(refused), "archive.limit");
    assert_eq!(listing(&env.folder()), ["a.bin.gz"]);
}
