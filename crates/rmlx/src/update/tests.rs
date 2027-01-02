//! Tests of self-update: signature, version and checksum checks, archive extraction, download limits, revert and
//! rollback.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair as _};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use blake2::Blake2b512;
use rmlx_net::Client;
use rmlx_types::{Check, OptionValue, Role, Settings, UpdateError, Updater};
use semver::Version;
use sha2::{Digest as _, Sha256};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::{Answer, BIN, Probe, SelfUpdate, archive, fetch, release, swap::rollback};

const OLD: &[u8] = b"the running binary";
const NEW: &[u8] = b"the new binary";

struct Key(Ed25519KeyPair);

impl Key {
    fn new() -> Self {
        Self(Ed25519KeyPair::generate().unwrap())
    }

    fn public(&self) -> String {
        STANDARD.encode([b"Ed".as_slice(), &[7; 8], self.0.public_key().as_ref()].concat())
    }

    fn sign(&self, data: &[u8], trusted: &str) -> String {
        let signature = self.0.sign(<Blake2b512 as blake2::Digest>::digest(data).as_slice());
        let global = self.0.sign(&[signature.as_ref(), trusted.as_bytes()].concat());
        let line = STANDARD.encode([b"ED".as_slice(), &[7; 8], signature.as_ref()].concat());
        format!("untrusted comment: test\n{line}\ntrusted comment: {trusted}\n{}\n", STANDARD.encode(global))
    }
}

struct Url(String);

impl Settings for Url {
    fn get(&self, key: &str) -> Option<OptionValue> {
        (key == "UPDATE_URL").then(|| OptionValue::Str(self.0.clone()))
    }
}

async fn serve(files: HashMap<String, (String, Vec<u8>)>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/rel", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&asked);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut request = vec![0; 4096];
            let n = stream.read(&mut request).await.unwrap();
            let path = String::from_utf8_lossy(&request[..n]).split(' ').nth(1).unwrap().to_owned();
            log.lock().unwrap().push(path.clone());
            let (status, body) = files.get(&path).cloned().unwrap_or(("404 Not Found".into(), Vec::new()));
            let length = if status.contains("X-No-Length") {
                String::new()
            } else {
                format!("Content-Length: {}\r\n", body.len())
            };
            let head = format!("HTTP/1.1 {status}\r\n{length}Connection: close\r\n\r\n");
            stream.write_all(&[head.as_bytes(), &body].concat()).await.unwrap();
        }
    });
    (base, asked)
}

fn archive_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    if cfg!(windows) {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, data) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        }
        return zip.finish().unwrap().into_inner();
    }
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for (name, data) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o755);
        tar.append_data(&mut header, name, *data).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

fn answers(line: &'static str) -> Probe {
    Arc::new(move |_: PathBuf| -> Answer { Box::pin(async move { Some(line.to_owned()) }) })
}

struct Fixture {
    dir: TempDir,
    update: SelfUpdate,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Fixture {
    async fn new(version: &str, signer: &Key, trusted: &Key, sum: Option<&str>) -> Self {
        let name = release::asset(version, env!("RMLX_TARGET"), cfg!(feature = "mega"));
        let archive = archive_of(&[("README.md", b"read me"), (BIN, NEW)]);
        let real = Sha256::digest(&archive).iter().map(|b| format!("{b:02x}")).collect::<String>();
        let sums = format!("{}  {name}\n", sum.unwrap_or(&real));
        let signature = signer.sign(sums.as_bytes(), &format!("rmlx {version}"));
        let ok = |body: Vec<u8>| ("200 OK".to_owned(), body);
        let files = HashMap::from([
            ("/rel/SHA256SUMS".to_owned(), ok(sums.into_bytes())),
            ("/rel/SHA256SUMS.minisig".to_owned(), ok(signature.into_bytes())),
            (format!("/rel/{name}"), ok(archive)),
        ]);
        Self::serving(files, trusted.public()).await
    }

    async fn serving(files: HashMap<String, (String, Vec<u8>)>, key: String) -> Self {
        let (base, asked) = serve(files).await;
        let dir = TempDir::new().unwrap();
        let exe = dir.path().join(BIN);
        std::fs::write(&exe, OLD).unwrap();
        let update = SelfUpdate {
            settings: Arc::new(Url(base)),
            client: Client::guarded(Role::Owner, false).unwrap(),
            key,
            running: Version::new(1, 0, 0),
            target: env!("RMLX_TARGET"),
            exe,
            container: false,
            probe: answers("rmlx 9.0.0 x86_64 (http)"),
        };
        Self { dir, update, asked }
    }

    fn files(&self) -> Vec<String> {
        let names = std::fs::read_dir(self.dir.path()).unwrap();
        let mut names = names.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect::<Vec<_>>();
        names.sort();
        names
    }

    fn read(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.dir.path().join(name)).unwrap()
    }

    fn asked_for_an_archive(&self) -> bool {
        self.asked.lock().unwrap().iter().any(|path| path.contains("rmlx-"))
    }
}

fn bak() -> String {
    Path::new(BIN).with_extension("bak").to_string_lossy().into_owned()
}

#[tokio::test]
async fn a_signed_newer_release_installs_keeps_rmlx_bak_and_rolls_back() {
    let key = Key::new();
    let f = Fixture::new("9.0.0", &key, &key, None).await;
    assert_eq!(f.update.check().await.unwrap(), Check::Available("9.0.0".into()));
    f.update.install("9.0.0").await.unwrap();
    let mut left = vec![bak(), BIN.to_owned()];
    left.sort();
    assert_eq!(f.files(), left, "no rmlx.new or download left");
    assert_eq!((f.read(BIN), f.read(&bak())), (NEW.to_vec(), OLD.to_vec()));

    let broken = rollback(&f.update.exe, f.dir.path(), &answers("no")).await;
    assert!(broken.is_err());
    assert_eq!((f.read(BIN), f.read(&bak())), (NEW.to_vec(), OLD.to_vec()), "one that doesn't run isn't taken");
    assert!(!rollback(&f.update.exe, f.dir.path(), &answers("rmlx 1.0.0")).await.unwrap());
    assert_eq!((f.read(BIN), f.read(&bak())), (OLD.to_vec(), NEW.to_vec()));
}

#[test]
fn a_minisign_2_signature_is_accepted() {
    let (key, signature) = (include_str!("minisign2.pub").trim(), include_bytes!("minisign2.minisig"));
    let release = release::verify(key, b"abc  file.zip\n", signature).unwrap();
    assert_eq!(release.version.to_string(), "1.0.0-rc.1");
    assert_eq!(release.sha256("file.zip").as_deref(), Some("abc"));
    assert!(release::verify(key, b"123  file.zip\n", signature).is_err());
    assert!(release::verify(super::key::KEY, b"abc  file.zip\n", signature).is_err());
}

#[test]
fn a_build_without_mega_takes_the_light_archive_or_else_the_full_one() {
    let key = Key::new();
    for (target, ext) in [("x86_64-pc-windows-msvc", "zip"), ("x86_64-unknown-linux-musl", "tar.gz")] {
        let (full, light) = (format!("rmlx-9.0.0-{target}.{ext}"), format!("rmlx-9.0.0-{target}-nomega.{ext}"));
        let release = |sums: String| {
            let signature = key.sign(sums.as_bytes(), "rmlx 9.0.0");
            release::verify(&key.public(), sums.as_bytes(), signature.as_bytes()).unwrap()
        };
        let both = release(format!("aa  {full}\nbb  {light}\n"));
        assert_eq!(both.pick(target, true), Some((full.clone(), "aa".into())));
        assert_eq!(both.pick(target, false), Some((light.clone(), "bb".into())));
        let one = release(format!("aa  {full}\n"));
        assert_eq!(one.pick(target, false), Some((full, "aa".into())));
        assert_eq!(release(format!("bb  {light}\n")).pick(target, true), None);
    }
    assert_eq!(release::asset("9.0.0", "aarch64-apple-darwin", false), "rmlx-9.0.0-aarch64-apple-darwin.tar.gz");
}

#[tokio::test]
async fn nothing_is_read_before_the_signature_checks() {
    let f = Fixture::new("0.1.0", &Key::new(), &Key::new(), None).await;
    assert_eq!(f.update.check().await, Err(UpdateError::Signature));
    assert_eq!(f.update.install("0.1.0").await, Err(UpdateError::Signature));
    assert!(!f.asked_for_an_archive());
    assert_eq!(f.files(), [BIN]);
    let key = Key::new();
    let mut f = Fixture::new("9.0.0", &key, &key, None).await;
    f.update.key = super::key::KEY.to_owned();
    assert_eq!(f.update.install("9.0.0").await, Err(UpdateError::Signature), "the built-in key trusts no other signer");
    assert!(!f.asked_for_an_archive());
    assert_eq!(f.files(), [BIN]);
}

#[tokio::test]
async fn an_older_or_equal_release_is_refused() {
    let key = Key::new();
    let equal = Fixture::new("1.0.0", &key, &key, None).await;
    assert_eq!(equal.update.check().await, Ok(Check::UpToDate));
    assert_eq!(equal.update.install("1.0.0").await, Err(UpdateError::Older));
    let older = Fixture::new("0.9.0", &key, &key, None).await;
    assert_eq!(older.update.check().await, Err(UpdateError::Older));
    assert_eq!(older.update.install("0.9.0").await, Err(UpdateError::Older));
    assert!(!equal.asked_for_an_archive() && !older.asked_for_an_archive());
    assert_eq!((equal.files(), older.files()), (vec![BIN.to_owned()], vec![BIN.to_owned()]));
}

#[tokio::test]
async fn an_archive_unlike_its_signed_sum_is_never_extracted() {
    let key = Key::new();
    let f = Fixture::new("9.0.0", &key, &key, Some(&"0".repeat(64))).await;
    assert_eq!(f.update.install("9.0.0").await, Err(UpdateError::Checksum));
    assert!(f.asked_for_an_archive());
    assert_eq!((f.files(), f.read(BIN)), (vec![BIN.to_owned()], OLD.to_vec()));
}

#[test]
fn only_the_plain_binary_at_the_archive_root_is_taken() {
    let dir = TempDir::new().unwrap();
    let (from, to) = (dir.path().join("a"), dir.path().join("sub").join("rmlx.new"));
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let refused = |archive: Vec<u8>, zip: bool, cap: u64| {
        std::fs::write(&from, archive).unwrap();
        assert_eq!(archive::extract(&from, zip, &to, cap), Err(UpdateError::Archive));
        assert!(!to.exists() && !dir.path().join(BIN).exists());
    };
    let options = zip::write::SimpleFileOptions::default;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("README.md", options()).unwrap();
    zip.start_file(BIN, options()).unwrap();
    zip.write_all(NEW).unwrap();
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for name in ["README.md", &format!("./{BIN}")] {
        let mut header = tar::Header::new_gnu();
        header.set_size(NEW.len() as u64);
        tar.append_data(&mut header, name, NEW).unwrap();
    }
    let good = [(zip.finish().unwrap().into_inner(), true), (tar.into_inner().unwrap().finish().unwrap(), false)];
    for (archive, zip) in good {
        std::fs::write(&from, archive).unwrap();
        archive::extract(&from, zip, &to, 1 << 20).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), NEW);
        std::fs::remove_file(&to).unwrap();
    }
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file(format!("../{BIN}"), options()).unwrap();
    zip.write_all(NEW).unwrap();
    refused(zip.finish().unwrap().into_inner(), true, 1 << 20);
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.add_symlink(BIN, "../../config.toml", options()).unwrap();
    refused(zip.finish().unwrap().into_inner(), true, 1 << 20);

    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Symlink);
    header.set_size(0);
    tar.append_link(&mut header, BIN, "../../config.toml").unwrap();
    refused(tar.into_inner().unwrap().finish().unwrap(), false, 1 << 20);

    let big = vec![0; 2048];
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    let mut header = tar::Header::new_gnu();
    header.set_size(big.len() as u64);
    tar.append_data(&mut header, BIN, big.as_slice()).unwrap();
    refused(tar.into_inner().unwrap().finish().unwrap(), false, 1024);
}

#[tokio::test]
async fn a_redirect_is_followed_and_downloads_stop_at_their_cap() {
    let files = HashMap::from([
        ("/rel/SHA256SUMS".to_owned(), ("302 Found\r\nLocation: /rel/elsewhere".to_owned(), Vec::new())),
        ("/rel/big".to_owned(), ("200 OK".to_owned(), vec![0; 100])),
        ("/rel/unsized".to_owned(), ("200 OK\r\nX-No-Length: 1".to_owned(), vec![0; 100])),
    ]);
    let f = Fixture::serving(files, Key::new().public()).await;
    assert_eq!(f.update.check().await, Err(UpdateError::Fetch));
    assert_eq!(*f.asked.lock().unwrap(), ["/rel/SHA256SUMS", "/rel/elsewhere"]);
    let big = f.update.url("big").unwrap();
    let to = f.dir.path().join("big");
    assert_eq!(fetch::to_file(&f.update.client, big, &to, 99).await, Err(UpdateError::Fetch));
    assert!(!to.exists());
    let unsized_ = f.update.url("unsized").unwrap();
    assert_eq!(
        fetch::to_file(&f.update.client, unsized_, &to, 99).await,
        Err(UpdateError::Fetch),
        "counted as it streams"
    );
    assert!(!to.exists());
}

#[tokio::test]
async fn a_new_binary_that_doesnt_answer_its_version_is_reverted() {
    let key = Key::new();
    let mut f = Fixture::new("9.0.0", &key, &key, None).await;
    f.update.probe = answers("rmlx 1.0.0 x86_64 (http)");
    assert_eq!(f.update.install("9.0.0").await, Err(UpdateError::Swap));
    assert_eq!((f.files(), f.read(BIN)), (vec![BIN.to_owned()], OLD.to_vec()));
}

#[tokio::test]
async fn in_a_container_nothing_is_fetched() {
    let key = Key::new();
    let mut f = Fixture::new("9.0.0", &key, &key, None).await;
    f.update.container = true;
    assert_eq!(f.update.check().await, Ok(Check::Off("update.in_container")));
    assert_eq!(f.update.install("9.0.0").await, Err(UpdateError::Off("update.in_container")));
    assert!(f.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn with_update_url_unset_nothing_is_fetched_and_a_container_still_says_so() {
    struct Unset;
    impl Settings for Unset {
        fn get(&self, _: &str) -> Option<OptionValue> {
            None
        }
    }
    let key = Key::new();
    let mut f = Fixture::new("9.0.0", &key, &key, None).await;
    f.update.settings = Arc::new(Unset);
    assert_eq!(f.update.check().await, Ok(Check::Off("update.no_source")));
    f.update.container = true;
    assert_eq!(f.update.check().await, Ok(Check::Off("update.in_container")));
    assert_eq!(f.update.install("9.0.0").await, Err(UpdateError::Off("update.in_container")));
    assert!(f.asked.lock().unwrap().is_empty());
}
