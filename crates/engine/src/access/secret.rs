//! Random tokens and their hashes; a token is shown once and only its hash kept. `random`, `token`, `hex`: OS
//! randomness; `hash`: SHA-256 hex; `same`: constant-time comparison.

use std::fmt::Write as _;

use aws_lc_rs::constant_time::verify_slices_are_equal;
use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::rand::fill;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the system has no randomness")]
pub struct NoRandom;

fn random(bytes: usize) -> Result<Vec<u8>, NoRandom> {
    let mut buf = vec![0u8; bytes];
    fill(&mut buf).map_err(|_| NoRandom)?;
    Ok(buf)
}

pub fn token(bytes: usize) -> Result<String, NoRandom> {
    Ok(URL_SAFE_NO_PAD.encode(random(bytes)?))
}

pub fn hex(bytes: usize) -> Result<String, NoRandom> {
    Ok(random(bytes)?.into_iter().fold(String::with_capacity(bytes * 2), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    }))
}

#[must_use]
pub fn hash(text: &str) -> String {
    digest(&SHA256, text.as_bytes()).as_ref().iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[must_use]
pub fn same(a: &str, b: &str) -> bool {
    verify_slices_are_equal(a.as_bytes(), b.as_bytes()).is_ok()
}
