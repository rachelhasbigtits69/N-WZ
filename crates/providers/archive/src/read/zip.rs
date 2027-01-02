//! zip extraction with ZipCrypto and AES passwords; every name and link is checked before anything is written.
//! `extract`; `error`: maps zip errors.

use std::io::{Read, Seek};

use rmlx_types::TaskError;
use zip::ZipArchive;
use zip::result::ZipError;

use super::Guard;
use crate::{failed, unsafe_entry, wrong_password};

pub(super) fn extract(input: impl Read + Seek, password: Option<&str>, guard: &mut Guard<'_>) -> Result<(), TaskError> {
    let mut zip = ZipArchive::new(input).map_err(error)?;
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).map_err(error)?;
        let name = entry.name().map_err(error)?;
        if entry.is_symlink() {
            return Err(unsafe_entry(format!("{name} is a link")));
        }
        guard.check(&name)?;
    }
    for i in 0..zip.len() {
        let mut entry = match password {
            Some(password) => zip.by_index_decrypt(i, password.as_bytes()),
            None => zip.by_index(i),
        }
        .map_err(error)?;
        let name = entry.name().map_err(error)?.into_owned();
        if entry.is_dir() {
            guard.dir(&name)?;
        } else {
            guard.file(&name, &mut entry)?;
        }
    }
    Ok(())
}

fn error(e: ZipError) -> TaskError {
    match e {
        ZipError::InvalidPassword | ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => {
            wrong_password(e.to_string())
        }
        e => failed(e),
    }
}
