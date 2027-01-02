//! Property test that a truncated built-in archive never panics the reader and leaves the task folder unchanged.

use std::fs;
use std::io::Write;

use proptest::prelude::*;
use rmlx_testkit::{Env, block_on, fixture_bytes};
use rmlx_types::{ExtractJob, Extractor, FileEntry, FileKind};
use tar::{Builder, Header};

use crate::BuiltIn;
use crate::testing::{Lock, listing, write, zip};

fn archive(env: &Env, kind: u8) -> String {
    let (a, b) = (fixture_bytes(3_000), fixture_bytes(5_000));
    let entries = [("a.bin", a.as_slice()), ("d/b.bin", b.as_slice())];
    match kind {
        0 => {
            zip(&env.folder().join("a.zip"), &entries, Lock::None, "");
            "a.zip".to_owned()
        }
        1 | 2 => {
            let mut tar = Builder::new(Vec::new());
            for (entry, bytes) in entries {
                let mut header = Header::new_gnu();
                header.set_size(bytes.len() as u64);
                tar.append_data(&mut header, entry, bytes).unwrap();
            }
            let raw = tar.into_inner().unwrap();
            if kind == 1 {
                fs::write(env.folder().join("a.tar"), &raw).unwrap();
                "a.tar".to_owned()
            } else {
                let mut gz = flate2::write::GzEncoder::new(Vec::new(), Default::default());
                gz.write_all(&raw).unwrap();
                fs::write(env.folder().join("a.tar.gz"), gz.finish().unwrap()).unwrap();
                "a.tar.gz".to_owned()
            }
        }
        _ => {
            write(&env.folder().join("src/a.bin"), &a);
            write(&env.folder().join("src/d/b.bin"), &b);
            sevenz_rust2::compress_to_path(env.folder().join("src"), env.folder().join("a.7z")).unwrap();
            fs::remove_dir_all(env.folder().join("src")).unwrap();
            "a.7z".to_owned()
        }
    }
}

fn config() -> ProptestConfig {
    let mut config = ProptestConfig::with_cases(48);
    config.failure_persistence = None;
    config
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn a_truncated_archive_returns_and_keeps_only_the_archive(kind in 0..4u8, seed in any::<usize>()) {
        let check = block_on(async move {
            let env = Env::start().await.map_err(|e| e.to_string())?;
            let name = archive(&env, kind);
            let bytes = fs::read(env.folder().join(&name)).map_err(|e| e.to_string())?;
            let cut = seed % bytes.len();
            fs::write(env.folder().join(&name), &bytes[..cut]).map_err(|e| e.to_string())?;
            let ctx = env.ctx();
            let job = ExtractJob {
                archive: FileEntry::new(name.clone(), 0, FileKind::Archive),
                into: "out".into(),
                password: None,
                limit: None,
            };
            if BuiltIn.extract(&job, &ctx).await.is_err() && listing(&env.folder()) != [name.as_str()] {
                return Err(format!("a truncated {name} left files behind"));
            }
            Ok(())
        });
        assert_eq!(check, Ok(()));
    }
}
