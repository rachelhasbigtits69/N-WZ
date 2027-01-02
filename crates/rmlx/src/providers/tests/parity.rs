//! Tests that names and split parts match WZML-X for each input and flag set through the real pipeline.

use super::pipeline::{noise, run, zip};

const KIB: usize = 1024;

struct Row {
    name: &'static str,
    wzml: &'static str,
    input: Vec<(&'static str, Vec<u8>)>,
    flags: &'static str,
    leech: bool,
    equal: bool,
    files: &'static [(&'static str, Option<u64>)],
    on_disk: &'static [&'static str],
}

fn rows() -> Vec<Row> {
    let inner = zip(&[("a.txt", b"alpha"), ("sub/b.txt", b"beta")]);
    let cut = inner.len() / 2;
    vec![
        Row {
            name: "-z on a mirrored folder",
            wzml: "common.py:1288-1306 (`{dl_path}.zip`), files_utils.py:444-446 (source removed)",
            input: vec![("d/a.txt", b"a".to_vec()), ("d/b.txt", b"b".to_vec())],
            flags: "-z",
            leech: false,
            equal: false,
            files: &[("d.zip", None)],
            on_disk: &["d.zip"],
        },
        Row {
            name: "-z on a leeched file",
            wzml: "common.py:1290-1300 (moved into `<stem>/`, zipped as `<stem>/<name>.zip`)",
            input: vec![("v.bin", b"v".to_vec())],
            flags: "-z",
            leech: true,
            equal: false,
            files: &[("v/v.bin.zip", None)],
            on_disk: &["v/v.bin.zip"],
        },
        Row {
            name: "-z leeched over the split size",
            wzml: "files_utils.py:402-424 (`-v<split_size>b` when leeching and size > split size), plan Z5 note \
                   (the built-in zip's volumes are cut from the finished zip)",
            input: vec![("d/a.bin", noise(2560 * KIB))],
            flags: "-z -sp 1048576",
            leech: true,
            equal: false,
            files: &[("d.zip.001", Some(1_048_576)), ("d.zip.002", Some(1_048_576)), ("d.zip.003", None)],
            on_disk: &["d.zip.001", "d.zip.002", "d.zip.003"],
        },
        Row {
            name: "-z leeched over the split size with EQUAL_SPLITS",
            wzml: "files_utils.py:404-408 (`size // parts + size % parts` of the source's size)",
            input: vec![("d/a.bin", noise(2560 * KIB))],
            flags: "-z -sp 1048576",
            leech: true,
            equal: true,
            files: &[
                ("d.zip.001", Some(873_814)),
                ("d.zip.002", Some(873_814)),
                ("d.zip.003", Some(873_814)),
                ("d.zip.004", None),
            ],
            on_disk: &["d.zip.001", "d.zip.002", "d.zip.003", "d.zip.004"],
        },
        Row {
            name: "-e on a single archive",
            wzml: "common.py:897 (`get_base_name` as the target), 905-912 (archives removed)",
            input: vec![("x.zip", inner.clone())],
            flags: "-e",
            leech: false,
            equal: false,
            files: &[("x/a.txt", Some(5)), ("x/sub/b.txt", Some(4))],
            on_disk: &["x/a.txt", "x/sub/b.txt"],
        },
        Row {
            name: "-e in a folder",
            wzml: "common.py:869-876 (first volumes and non-rar archives), 897 (`dirpath` as the target), 905-912",
            input: vec![("d/a.zip", inner.clone()), ("d/c.txt", b"c".to_vec())],
            flags: "-e",
            leech: false,
            equal: false,
            files: &[("d/a.txt", Some(5)), ("d/c.txt", Some(1)), ("d/sub/b.txt", Some(4))],
            on_disk: &["d/a.txt", "d/c.txt", "d/sub/b.txt"],
        },
        Row {
            name: "-j on numbered parts",
            wzml: "files_utils.py:247-274 (`<name>.0…2` not 7z or zip: `cat <name>.*`, parts removed)",
            input: vec![("d/x.bin.001", noise(10)), ("d/x.bin.002", noise(20)), ("d/x.bin.003", noise(30))],
            flags: "-j",
            leech: false,
            equal: false,
            files: &[("d/x.bin", Some(60))],
            on_disk: &["d/x.bin"],
        },
        Row {
            name: "-j -e on a cut zip",
            wzml: "task_listener.py:236-246 (join before extract), files_utils.py:252-255 (the second part has no \
                   zip signature, so it is joined)",
            input: vec![("d/y.zip.001", inner[..cut].to_vec()), ("d/y.zip.002", inner[cut..].to_vec())],
            flags: "-j -e",
            leech: false,
            equal: false,
            files: &[("d/a.txt", Some(5)), ("d/sub/b.txt", Some(4))],
            on_disk: &["d/a.txt", "d/sub/b.txt"],
        },
        Row {
            name: "-e -z on a single archive",
            wzml: "task_listener.py:240-246 then 318-326: extracted into `x/`, which is zipped as `x.zip`",
            input: vec![("x.zip", inner)],
            flags: "-e -z",
            leech: false,
            equal: false,
            files: &[("x.zip", None)],
            on_disk: &["x.zip"],
        },
        Row {
            name: "a document leeched over the split size",
            wzml: "common.py:1308-1350, files_utils.py:277-304 (`split --numeric-suffixes=1 --suffix-length=3`); \
                   plan F1: byte ranges, nothing written",
            input: vec![("big.bin", noise(2560 * KIB))],
            flags: "-sp 1048576 -doc",
            leech: true,
            equal: false,
            files: &[
                ("big.bin.001", Some(1_048_576)),
                ("big.bin.002", Some(1_048_576)),
                ("big.bin.003", Some(524_288)),
            ],
            on_disk: &["big.bin"],
        },
        Row {
            name: "a document leeched with EQUAL_SPLITS",
            wzml: "common.py:1332-1337 (`f_size // parts + f_size % parts`)",
            input: vec![("big.bin", noise(2560 * KIB))],
            flags: "-sp 1048576 -doc",
            leech: true,
            equal: true,
            files: &[("big.bin.001", Some(873_814)), ("big.bin.002", Some(873_814)), ("big.bin.003", Some(873_812))],
            on_disk: &["big.bin"],
        },
        Row {
            name: "-ns on a single file",
            wzml: "common.py:1063-1102 (the stem only, the extension kept)",
            input: vec![("Movie.2019.txt", b"m".to_vec())],
            flags: "-ns 2019:2020",
            leech: false,
            equal: false,
            files: &[("Movie.2020.txt", Some(1))],
            on_disk: &["Movie.2020.txt"],
        },
        Row {
            name: "excluded extensions",
            wzml: "files_utils.py:218-224, startup.py:312-316 (`aria2` and `!qB` always); plan A4-10 note (`!qB` \
                   compared without case)",
            input: vec![("d/a.mkv.aria2", b"a".to_vec()), ("d/b.!qB", b"b".to_vec()), ("d/c.txt", b"c".to_vec())],
            flags: "",
            leech: false,
            equal: false,
            files: &[("d/c.txt", Some(1))],
            on_disk: &["d/c.txt"],
        },
    ]
}

#[tokio::test]
async fn names_and_parts_match_wzml_x() {
    let mut wrong = Vec::new();
    for row in rows() {
        let out = run(&row.input, row.flags, row.leech, row.equal).await;
        let mut files: Vec<_> = out.files.iter().map(|(p, s)| (p.as_str(), *s)).collect();
        files.sort_unstable();
        let names: Vec<_> = files.iter().map(|f| f.0).collect();
        let sizes_match = row.files.iter().zip(&files).all(|((_, want), (_, got))| want.is_none_or(|w| w == *got));
        let expected: Vec<_> = row.files.iter().map(|f| f.0).collect();
        if names != expected || !sizes_match || out.on_disk != row.on_disk {
            wrong.push(format!(
                "{} ({}): `{}`\n  files {files:?}, want {:?}\n  on disk {:?}, want {:?}",
                row.name, row.wzml, row.flags, row.files, out.on_disk, row.on_disk
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
