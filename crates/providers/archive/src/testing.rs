//! Test helpers: `Gigabytes`: size settings; `spec`, `view`: task specs; `zip`: writes a test archive; `seven_zip`:
//! finds 7-Zip; `listing`, `write`: files.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use rmlx_types::{
    Destination, EngineHint, OptionValue, Origin, Settings, Source, TaskOptions, TaskSpec, TaskView, UserId,
};
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipWriter};

pub(crate) struct NoSettings;

impl Settings for NoSettings {
    fn get(&self, _: &str) -> Option<OptionValue> {
        None
    }
}

pub(crate) struct Gigabytes(pub(crate) Vec<(&'static str, f64)>);

impl Settings for Gigabytes {
    fn get(&self, key: &str) -> Option<OptionValue> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, g)| OptionValue::Float(*g))
    }
}

pub(crate) fn spec(opts: TaskOptions, leech: bool) -> TaskSpec {
    let dest = if leech { Destination::leech() } else { Destination::Rclone { path: Some("r:x".into()) } };
    TaskSpec {
        owner: UserId(1),
        origin: Origin::Api { token: 1 },
        source: Source::Magnet("m".into()),
        engine: EngineHint::Auto,
        opts,
        dest,
    }
}

pub(crate) fn view(spec: &TaskSpec) -> TaskView<'_> {
    TaskView { spec, settings: &NoSettings }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Lock {
    None,
    ZipCrypto,
    Aes,
}

pub(crate) fn zip(path: &Path, entries: &[(&str, &[u8])], lock: Lock, password: &str) {
    let mut zip = ZipWriter::new(File::create(path).unwrap());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let options = match lock {
        Lock::None => options,
        Lock::ZipCrypto => {
            use zip::unstable::write::FileOptionsExt;
            options.with_deprecated_encryption(password.as_bytes()).unwrap()
        }
        Lock::Aes => options.with_aes_encryption(AesMode::Aes256, password),
    };
    for (name, bytes) in entries {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

pub(crate) fn seven_zip() -> Option<PathBuf> {
    std::env::var_os("RMLX_7Z")
        .map(PathBuf::from)
        .into_iter()
        .chain([PathBuf::from("C:/Program Files/7-Zip/7z.exe")])
        .find(|p| p.is_file())
        .or_else(|| rmlx_testkit::tools::require("7z"))
}

pub(crate) fn listing(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = rmlx_tools::files::walk(dir)
        .unwrap()
        .iter()
        .map(|p| p.strip_prefix(dir).unwrap().to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/"))
        .collect();
    found.sort();
    found
}

pub(crate) fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}
