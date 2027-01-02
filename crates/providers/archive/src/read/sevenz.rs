//! 7z extraction through `sevenz-rust2`, AES included, with every name and link checked before writing. `is_link`;
//! `extract`; `error`: under a password, most decode errors mean a wrong key.

use std::io::{Read, Seek};

use rmlx_types::TaskError;
use sevenz_rust2::{ArchiveEntry, ArchiveReader, Error, Password};

use super::Guard;
use crate::{failed, unsafe_entry, wrong_password};

const REPARSE_POINT: u32 = 0x400;
const UNIX_EXTENSION: u32 = 0x8000;
const S_IFMT: u32 = 0o170_000;
const S_IFLNK: u32 = 0o120_000;

fn is_link(entry: &ArchiveEntry) -> bool {
    let attributes = entry.windows_attributes;
    entry.has_windows_attributes
        && (attributes & REPARSE_POINT != 0
            || attributes & UNIX_EXTENSION != 0 && (attributes >> 16) & S_IFMT == S_IFLNK)
}

pub(super) fn extract(input: impl Read + Seek, password: Option<&str>, guard: &mut Guard<'_>) -> Result<(), TaskError> {
    let error = |e| error(e, password.is_some());
    let password = password.map_or_else(Password::empty, Password::new);
    let mut reader = ArchiveReader::new(input, password).map_err(error)?;
    for entry in &reader.archive().files {
        if is_link(entry) {
            return Err(unsafe_entry(format!("{} is a link", entry.name)));
        }
        guard.check(&entry.name)?;
    }
    let mut stopped = None;
    let read = reader.for_each_entries(|entry, data| {
        let done = match () {
            () if entry.is_anti_item => Ok(()),
            () if entry.is_directory => guard.dir(&entry.name),
            () => guard.file(&entry.name, data),
        };
        done.map(|()| true).map_err(|e| {
            stopped = Some(e);
            Error::Other("stopped".into())
        })
    });
    match (stopped, read) {
        (Some(e), _) => Err(e),
        (None, read) => read.map_err(error),
    }
}

fn error(e: Error, encrypted: bool) -> TaskError {
    match e {
        Error::PasswordRequired | Error::MaybeBadPassword(_) => wrong_password(e.to_string()),
        Error::BadSignature(_) | Error::FileOpen(..) => failed(e),
        e if encrypted => wrong_password(e.to_string()),
        e => failed(e),
    }
}
