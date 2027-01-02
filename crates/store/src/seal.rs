//! Encryption of stored secrets with `MASTER_KEY` (AES-256-GCM, fresh nonce). `MasterKey`: parses the hex key without
//! echoing it; `seal` and `open`: bound to the record name, so values cannot move between records.

use std::fmt;

use aws_lc_rs::aead::{AES_256_GCM, Aad, NONCE_LEN, Nonce, RandomizedNonceKey};
use zeroize::Zeroizing;

use crate::StoreError;

pub struct MasterKey(RandomizedNonceKey);

impl MasterKey {
    pub fn parse(hex: &str) -> Result<Self, StoreError> {
        let hex = hex.trim().as_bytes();
        if hex.len() != 64 {
            return Err(StoreError::MasterKey);
        }
        let mut bytes = Zeroizing::new([0u8; 32]);
        for (byte, &[high, low]) in bytes.iter_mut().zip(hex.as_chunks::<2>().0) {
            *byte = (digit(high)? << 4) | digit(low)?;
        }
        RandomizedNonceKey::new(&AES_256_GCM, &*bytes).map(Self).map_err(|_| StoreError::MasterKey)
    }

    pub fn seal(&self, record: &str, clear: &[u8]) -> Result<Vec<u8>, StoreError> {
        let mut sealed = clear.to_vec();
        let nonce = self
            .0
            .seal_in_place_append_tag(Aad::from(record), &mut sealed)
            .map_err(|_| StoreError::Seal(record.into()))?;
        let mut out = nonce.as_ref().to_vec();
        out.append(&mut sealed);
        Ok(out)
    }

    pub fn open(&self, record: &str, sealed: &[u8]) -> Result<Vec<u8>, StoreError> {
        let wrong = || StoreError::Seal(record.into());
        let (nonce, body) = sealed.split_at_checked(NONCE_LEN).ok_or_else(wrong)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| wrong())?;
        let mut body = body.to_vec();
        let len = self.0.open_in_place(nonce, Aad::from(record), &mut body).map_err(|_| wrong())?.len();
        body.truncate(len);
        Ok(body)
    }
}

fn digit(c: u8) -> Result<u8, StoreError> {
    char::from(c).to_digit(16).and_then(|d| u8::try_from(d).ok()).ok_or(StoreError::MasterKey)
}

impl fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

#[cfg(test)]
mod tests {
    use super::MasterKey;

    const HEX: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    #[test]
    fn a_sealed_value_opens_only_under_its_key_and_record() {
        let key = MasterKey::parse(HEX).unwrap();
        let sealed = key.seal("users/1", b"session").unwrap();
        assert_eq!(key.open("users/1", &sealed).unwrap(), b"session");
        assert_ne!(key.seal("users/1", b"session").unwrap(), sealed, "a fresh nonce each time");
        assert!(key.open("users/2", &sealed).is_err());
        let mut flipped = sealed.clone();
        flipped[20] ^= 1;
        assert!(key.open("users/1", &flipped).is_err());
        let other = MasterKey::parse(&HEX.replace('0', "f")).unwrap();
        assert!(other.open("users/1", &sealed).is_err());
    }

    #[test]
    fn a_bad_key_is_refused_without_showing_it() {
        for bad in ["", "abc", &HEX[2..], &HEX.replace('a', "g")] {
            let err = MasterKey::parse(bad).unwrap_err().to_string();
            assert!(err.contains("MASTER_KEY") && !err.contains("0102"), "{err}");
        }
        assert_eq!(format!("{:?}", MasterKey::parse(HEX).unwrap()), "***");
    }
}
