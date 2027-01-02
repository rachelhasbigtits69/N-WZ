//! Passphrase sealing byte-compatible with WZML-X: scrypt then AES-256-GCM, kept as JSON. `session_aad`: binds a
//! session to its Telegram id; `derive`: scrypt on a blocking thread, at most two at once, the permit held by that
//! thread; `seal`, `seal_with`: encrypt into a record; `open`, `open_with`: decrypt, refusing costly record
//! parameters; `needs_reseal`: sealed with older parameters.

use std::fmt;

use aws_lc_rs::aead::{AES_256_GCM, Aad, Nonce, RandomizedNonceKey};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rmlx_types::Secret;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

const N: u64 = 1 << 15;
const R: u32 = 8;
const P: u32 = 1;
const SALT_LEN: usize = 16;
const MAX_MEM: u64 = 128 * 1024 * 1024;
const MAX_WORK: u64 = 1 << 20;

pub const EXPORT_AAD: &[u8] = b"wzmlx.usettings.v1";

#[must_use]
pub fn session_aad(telegram: i64) -> Vec<u8> {
    format!("wzmlx.usess.v1:{telegram}").into_bytes()
}

static GATE: Semaphore = Semaphore::const_new(2);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub v: u32,
    pub kdf: String,
    pub n: u64,
    pub r: u32,
    pub p: u32,
    pub salt: String,
    pub nonce: String,
    pub ct: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SealError {
    #[error("the passphrase is empty")]
    Empty,
    #[error("wrong passphrase, or the record was modified")]
    BadPassphrase,
    #[error("the record's scrypt parameters are out of bounds")]
    Params,
    #[error("sealing failed")]
    Failed,
}

pub struct Key {
    bytes: Zeroizing<[u8; 32]>,
    salt: Vec<u8>,
    n: u64,
    r: u32,
    p: u32,
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(***)")
    }
}

pub async fn derive(passphrase: &str, salt: &[u8], n: u64, r: u32, p: u32) -> Result<Key, SealError> {
    if passphrase.is_empty() {
        return Err(SealError::Empty);
    }
    let memory =
        u64::from(r).checked_mul(128).and_then(|r128| r128.checked_mul(n.checked_add(2)?.checked_add(p.into())?));
    let work = n.checked_mul(u64::from(r) * u64::from(p));
    if !n.is_power_of_two() || n < 2 || memory.is_none_or(|m| m > MAX_MEM) || work.is_none_or(|w| w > MAX_WORK) {
        return Err(SealError::Params);
    }
    let log_n = u8::try_from(n.trailing_zeros()).map_err(|_| SealError::Params)?;
    let params = scrypt::Params::new(log_n, r, p).map_err(|_| SealError::Params)?;
    let permit = GATE.acquire().await.map_err(|_| SealError::Failed)?;
    let (passphrase, owned_salt) = (Zeroizing::new(passphrase.as_bytes().to_vec()), salt.to_vec());
    let bytes = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mut key = Zeroizing::new([0u8; 32]);
        scrypt::scrypt(&passphrase, &owned_salt, &params, &mut *key).map(|()| key)
    })
    .await
    .map_err(|_| SealError::Failed)?
    .map_err(|_| SealError::Failed)?;
    Ok(Key { bytes, salt: salt.to_vec(), n, r, p })
}

pub async fn seal(passphrase: &str, aad: &[u8], plaintext: &str) -> Result<(Record, Key), SealError> {
    let mut salt = [0u8; SALT_LEN];
    aws_lc_rs::rand::fill(&mut salt).map_err(|_| SealError::Failed)?;
    let key = derive(passphrase, &salt, N, R, P).await?;
    Ok((seal_with(&key, aad, plaintext)?, key))
}

pub fn seal_with(key: &Key, aad: &[u8], plaintext: &str) -> Result<Record, SealError> {
    let cipher = RandomizedNonceKey::new(&AES_256_GCM, &*key.bytes).map_err(|_| SealError::Failed)?;
    let mut ct = plaintext.as_bytes().to_vec();
    let nonce = cipher.seal_in_place_append_tag(Aad::from(aad), &mut ct).map_err(|_| SealError::Failed)?;
    Ok(Record {
        v: 1,
        kdf: "scrypt".into(),
        n: key.n,
        r: key.r,
        p: key.p,
        salt: STANDARD.encode(&key.salt),
        nonce: STANDARD.encode(nonce.as_ref()),
        ct: STANDARD.encode(ct),
    })
}

pub async fn open(passphrase: &str, aad: &[u8], record: &Record) -> Result<(Secret, Key), SealError> {
    let salt = STANDARD.decode(&record.salt).map_err(|_| SealError::BadPassphrase)?;
    let key = derive(passphrase, &salt, record.n, record.r, record.p).await?;
    Ok((open_with(&key, aad, record)?, key))
}

pub fn open_with(key: &Key, aad: &[u8], record: &Record) -> Result<Secret, SealError> {
    let bad = |_| SealError::BadPassphrase;
    let nonce = STANDARD.decode(&record.nonce).map_err(|_| SealError::BadPassphrase)?;
    let nonce = Nonce::try_assume_unique_for_key(&nonce).map_err(bad)?;
    let mut body = Zeroizing::new(STANDARD.decode(&record.ct).map_err(|_| SealError::BadPassphrase)?);
    let cipher = RandomizedNonceKey::new(&AES_256_GCM, &*key.bytes).map_err(bad)?;
    let clear = cipher.open_in_place(nonce, Aad::from(aad), &mut body).map_err(bad)?;
    Ok(Secret::new(std::str::from_utf8(clear).map_err(|_| SealError::BadPassphrase)?))
}

#[must_use]
pub fn needs_reseal(record: &Record) -> bool {
    (record.n, record.r, record.p) != (N, R, P)
}

#[cfg(test)]
mod tests {
    use super::{Record, SealError, derive, open, open_with, session_aad};

    const WZMLX: &str = r#"{"v": 1, "kdf": "scrypt", "n": 32768, "r": 8, "p": 1, "salt": "2ZnMzL5V0ByN86BQjAvqVg==", "nonce": "TVVlU4MTnoa5IvQI", "ct": "94TstlT0+K8TokcvDW5HY6qxRS7sMgw+hPOS4VHUsd3hOTEpzPKmnQRq"}"#;

    #[tokio::test]
    async fn a_record_sealed_by_wzmlx_opens_only_with_its_passphrase_and_user() {
        let record: Record = serde_json::from_str(WZMLX).unwrap();
        let (session, key) = open("correct horse battery", &session_aad(6_000_000_008), &record).await.unwrap();
        assert_eq!(session.expose(), "1BVtsOK8Bu5-session-string");
        assert_eq!(open_with(&key, &session_aad(6_000_000_009), &record).unwrap_err(), SealError::BadPassphrase);
        let wrong = open("correct horse batterY", &session_aad(6_000_000_008), &record).await.unwrap_err();
        assert_eq!(wrong, SealError::BadPassphrase);
    }

    #[tokio::test]
    async fn a_record_costing_more_than_four_of_ours_is_refused_before_deriving() {
        assert_eq!(derive("passphrase", b"salt", 1 << 16, 8, 4).await.unwrap_err(), SealError::Params);
    }

    #[tokio::test]
    async fn an_odd_n_or_more_than_128_mib_is_refused_before_deriving() {
        assert_eq!(derive("passphrase", b"salt", 3, 8, 1).await.unwrap_err(), SealError::Params);
        assert_eq!(derive("passphrase", b"salt", 1 << 20, 1, 1).await.unwrap_err(), SealError::Params);
    }
}
