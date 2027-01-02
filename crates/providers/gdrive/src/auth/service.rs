//! Service accounts from `accounts.zip`. `read_zip`: every JSON key, sorted by name; `Account::assertion`: signed JWT
//! for a token request.

use std::io::{Cursor, Read};

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use rmlx_types::TaskError;
use serde::Deserialize;

pub(crate) struct Account {
    pub file: String,
    pub email: String,
    pub token_uri: String,
    key: RsaKeyPair,
}

#[derive(Deserialize)]
struct Json {
    client_email: String,
    private_key: String,
    #[serde(default = "token_uri")]
    token_uri: String,
}

fn token_uri() -> String {
    "https://oauth2.googleapis.com/token".to_owned()
}

pub(crate) fn read_zip(bytes: &[u8]) -> Result<Vec<Account>, TaskError> {
    let bad = |file: &str, why: String| {
        TaskError::with_args("dl_gdrive.bad_accounts", &[("file", file), ("error", &why)], why.clone())
    };
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| bad("accounts.zip", e.to_string()))?;
    let mut accounts = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| bad("accounts.zip", e.to_string()))?;
        let path = entry.name().map_err(|e| bad("accounts.zip", e.to_string()))?;
        let file = path.rsplit('/').next().unwrap_or_default().to_owned();
        if !entry.is_file() || !file.ends_with(".json") {
            continue;
        }
        let mut text = String::new();
        entry.read_to_string(&mut text).map_err(|e| bad(&file, e.to_string()))?;
        let json: Json = serde_json::from_str(&text).map_err(|e| bad(&file, e.to_string()))?;
        let key = pem_key(&json.private_key).ok_or_else(|| bad(&file, "private_key is no PKCS#8 RSA key".into()))?;
        accounts.push(Account { file, email: json.client_email, token_uri: json.token_uri, key });
    }
    accounts.sort_by(|a, b| a.file.cmp(&b.file));
    Ok(accounts)
}

fn pem_key(pem: &str) -> Option<RsaKeyPair> {
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).map(str::trim).collect();
    RsaKeyPair::from_pkcs8(&STANDARD.decode(body).ok()?).ok()
}

impl Account {
    pub fn assertion(&self, scope: &str, now: i64) -> Option<String> {
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
        let claims = serde_json::json!({
            "iss": self.email, "scope": scope, "aud": self.token_uri, "iat": now, "exp": now + 3600,
        });
        let signed = format!("{header}.{}", URL_SAFE_NO_PAD.encode(claims.to_string()));
        let mut signature = vec![0; self.key.public_modulus_len()];
        self.key.sign(&RSA_PKCS1_SHA256, &SystemRandom::new(), signed.as_bytes(), &mut signature).ok()?;
        Some(format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature)))
    }
}
