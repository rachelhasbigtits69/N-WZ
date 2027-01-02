//! Tests name sanitising and that links out of a task folder are refused and skipped.

use std::fs;
use std::io::Read;
use std::path::Path;

use proptest::prelude::*;

use super::{beneath, create, folder, name, remove, walk};

proptest! {
    #[test]
    fn a_sanitized_name_is_one_safe_component(raw in any::<String>()) {
        let safe = name(&raw);
        prop_assert!(!safe.is_empty() && safe.len() <= 255);
        prop_assert!(!safe.contains(['/', '\\']) && !safe.contains("..") && !safe.starts_with('.'));
        prop_assert!(!safe.chars().any(char::is_control));
    }
}

#[test]
fn names_keep_what_is_safe() {
    assert_eq!(name("../../etc/passwd"), "etcpasswd");
    assert_eq!(name(".hidden..name\u{7}"), "hidden.name");
    assert_eq!(name(""), "_");
    assert_eq!(name(&"é".repeat(200)).len(), 254);
}

#[cfg(windows)]
#[test]
fn windows_device_names_are_not_kept() {
    for device in ["CON", "nul.txt", "Com1.tar.gz", "LPT9", "aux .srt", "PRN.", "COM¹.mkv", "conin$"] {
        assert_eq!(name(device), format!("_{}", device.trim_end_matches('.')));
    }
    for kept in ["CONSOLE.txt", "COM0", "LPT10", "nul-x", "con_tent.mkv", "COMX"] {
        assert_eq!(name(kept), kept);
    }
}

#[test]
fn a_folder_is_found_under_the_name_it_was_made_with() {
    for stem in ["Movie ", "Season 1. ", "Vol...", " .", "Plain"] {
        let tmp = tempfile::tempdir().unwrap();
        for made in [name(stem), folder(stem).to_owned()] {
            fs::create_dir_all(tmp.path().join(&made)).unwrap();
            fs::write(tmp.path().join(&made).join("a"), "x").unwrap();
        }
    }
}

fn link(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).unwrap();
        true
    }
    #[cfg(windows)]
    {
        if target.is_dir() {
            let mut made = std::process::Command::new("cmd");
            made.args(["/C", "mklink", "/J"]).arg(link).arg(target);
            return made.output().unwrap().status.success();
        }
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }
}

#[test]
fn links_out_of_the_folder_are_refused_and_skipped() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, outside) = (tmp.path().join("task"), tmp.path().join("data"));
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(root.join("sub/real.txt"), "ok").unwrap();
    fs::write(outside.join("config.toml"), "BOT_TOKEN").unwrap();

    let mut read = String::new();
    beneath(&root, Path::new("sub/real.txt")).unwrap().read_to_string(&mut read).unwrap();
    assert_eq!(read, "ok");
    assert!(beneath(&root, &root.join("sub/real.txt")).is_ok());
    assert!(beneath(&root, Path::new("../data/config.toml")).is_err());
    assert!(beneath(&root, &outside.join("config.toml")).is_err());

    assert!(link(&outside, &root.join("linked")), "a junction or symlink to a folder can always be made");
    assert!(beneath(&root, Path::new("linked/config.toml")).is_err());
    if link(&outside.join("config.toml"), &root.join("file.toml")) {
        assert!(beneath(&root, Path::new("file.toml")).is_err());
    } else {
        eprintln!("skipped the file symlink: this account can't make one");
    }
    assert_eq!(walk(&root).unwrap(), [root.join("sub/real.txt")]);

    assert!(create(&root, Path::new("linked/config.toml"), false).is_err());
    assert!(create(&root, Path::new("linked/new/x"), true).is_err());
    assert!(remove(&root, Path::new("linked/config.toml")).is_err());
    assert_eq!(fs::read_to_string(outside.join("config.toml")).unwrap(), "BOT_TOKEN");
    std::io::Write::write_all(&mut create(&root, Path::new("made/x.txt"), false).unwrap(), b"new").unwrap();
    assert_eq!(fs::read_to_string(root.join("made/x.txt")).unwrap(), "new");
    remove(&root, Path::new("made")).unwrap();
    assert!(!root.join("made").exists());
}
