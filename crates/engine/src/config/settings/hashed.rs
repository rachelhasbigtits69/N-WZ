//! Keeps `WEB_ACCESS_PASSWORD` only as an argon2id hash. `hashed`: hashes a plain value on read or edit, never an empty one;
//! `password_matches`: slow check, run on a blocking thread.

use argon2::Argon2;
use argon2::password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash};

use super::ConfigError;
use rmlx_types::OptionValue;

pub(super) const HASHED: &[&str] = &["WEB_ACCESS_PASSWORD"];

pub(super) fn hashed(key: &str, value: OptionValue) -> Result<OptionValue, ConfigError> {
    if !HASHED.contains(&key) {
        return Ok(value);
    }
    let OptionValue::Str(text) = value else { return Err(ConfigError::Parse(key.into())) };
    if text.starts_with("$argon2id$") {
        return Ok(OptionValue::Str(text));
    }
    if text.trim().is_empty() {
        return Err(ConfigError::Parse(key.into()));
    }
    let hash =
        Argon2::default().hash_password(text.as_bytes()).map_err(|_| ConfigError::Parse(key.into()))?.to_string();
    Ok(OptionValue::Str(hash))
}

#[must_use]
pub fn password_matches(hash: &str, given: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else { return false };
    Argon2::default().verify_password(given.as_bytes(), &parsed).is_ok()
}
