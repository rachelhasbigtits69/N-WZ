//! The `archive` provider: built-in reader and zip writer, the 7z and HatchZip tools, and join, extract and compress
//! steps. `extractors`, `compressors`, `steps`: constructors, built-in first; `unsafe_entry`, `over_limit`,
//! `wrong_password`, `failed`: errors; `fatal`: only safety refusals and a used-up archive fail the task; `is`: tests an
//! error's key; `gib`: a size setting in bytes; `entry`, `size_of`: file helpers.

mod meter;
mod read;
mod steps;
mod tool;
mod write;

#[cfg(test)]
mod testing;

use std::sync::Arc;

use rmlx_tools::Host;
use rmlx_types::{Compressor, Extractor, FileEntry, FileKind, OptionValue, Provider, Settings, Step, TaskError};

use tool::{HatchZip, SevenZ};

#[derive(Debug, Clone, Copy)]
pub(crate) struct BuiltIn;

impl Provider for BuiltIn {
    fn id(&self) -> &str {
        "archive"
    }
}

#[must_use]
pub fn extractors(host: &Host) -> Vec<Arc<dyn Extractor>> {
    vec![Arc::new(BuiltIn), Arc::new(SevenZ::new(host))]
}

#[must_use]
pub fn compressors(host: &Host) -> Vec<Arc<dyn Compressor>> {
    vec![Arc::new(BuiltIn), Arc::new(SevenZ::new(host))]
}

#[must_use]
pub fn steps(
    host: &Host,
    extractors: Vec<Arc<dyn Extractor>>,
    compressors: Vec<Arc<dyn Compressor>>,
) -> Vec<Arc<dyn Step>> {
    let in_place = HatchZip::new(host).map(|tool| Arc::new(tool) as Arc<dyn Extractor>);
    vec![
        Arc::new(steps::Join),
        Arc::new(steps::Extract { extractors, in_place }),
        Arc::new(steps::Compress { compressors }),
    ]
}

pub(crate) fn unsafe_entry(detail: impl Into<String>) -> TaskError {
    TaskError::failed("archive.unsafe", detail)
}

pub(crate) fn over_limit(limit: u64) -> TaskError {
    TaskError::failed("archive.limit", format!("more than {limit} bytes"))
}

pub(crate) fn wrong_password(detail: impl Into<String>) -> TaskError {
    TaskError::failed("archive.password", detail)
}

pub(crate) fn failed(detail: impl ToString) -> TaskError {
    TaskError::failed("archive.failed", detail.to_string())
}

pub(crate) fn fatal(error: &TaskError) -> bool {
    *error == TaskError::Cancelled || is(error, &["archive.unsafe", "archive.limit", "archive.used_up"])
}

pub(crate) fn is(error: &TaskError, keys: &[&str]) -> bool {
    matches!(error, TaskError::Failed { key, .. } if keys.contains(&key.as_str()))
}

pub(crate) fn gib(settings: &dyn Settings, key: &str) -> Option<u64> {
    let gib = match settings.get(key)? {
        OptionValue::Float(g) => g,
        OptionValue::Int(g) => g as f64,
        _ => return None,
    };
    (gib > 0.0).then_some((gib * 1024.0 * 1024.0 * 1024.0) as u64)
}

pub(crate) fn entry(path: std::path::PathBuf, size: u64, step: rmlx_types::StepId) -> rmlx_types::FileEntry {
    use rmlx_types::names::{is_archive, is_volume};
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let kind = if is_archive(&name) || is_volume(&name) { FileKind::Archive } else { FileKind::Other };
    FileEntry { origin_step: Some(step), ..FileEntry::new(path, size, kind) }
}

pub(crate) fn size_of(path: &std::path::Path) -> u64 {
    if path.is_dir() {
        let walked = rmlx_tools::files::walk(path).unwrap_or_default();
        walked.iter().filter_map(|p| p.metadata().ok()).map(|m| m.len()).sum()
    } else {
        path.metadata().map_or(0, |m| m.len())
    }
}
