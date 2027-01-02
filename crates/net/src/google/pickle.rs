//! Reads a pickled Google credentials `token.pickle` without Python. `OAuth`: tokens, client and scopes; `read`:
//! decodes it or names the bad file; `expiry`, `days_from_civil`: the pickled date as Unix time.

use std::collections::BTreeMap;

use rmlx_types::{Secret, TaskError};
use serde_pickle::{DeOptions, HashableValue, Value};

const TOKEN_URI: &str = "https://oauth2.googleapis.com/token";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuth {
    pub token: Option<Secret>,
    pub expiry: Option<i64>,
    pub refresh_token: Secret,
    pub client_id: String,
    pub client_secret: Secret,
    pub token_uri: String,
    pub scopes: Vec<String>,
}

pub fn read(bytes: &[u8], file: &str) -> Result<OAuth, TaskError> {
    let bad =
        |why: String| TaskError::with_args("dl_gdrive.bad_token", &[("file", file), ("error", &why)], why.clone());
    let options = DeOptions::new().keep_restore_state().replace_unresolved_globals();
    let value = serde_pickle::value_from_slice(bytes, options).map_err(|e| bad(e.to_string()))?;
    let Value::Dict(state) = value else { return Err(bad("not a Credentials object".into())) };
    let text = |key: &str| match get(&state, key) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    };
    let need = |key: &str| text(key).ok_or_else(|| bad(format!("{key} is missing")));
    let scopes = match get(&state, "_scopes") {
        Some(Value::List(list) | Value::Tuple(list)) => {
            list.iter().filter_map(|v| if let Value::String(s) = v { Some(s.clone()) } else { None }).collect()
        }
        _ => Vec::new(),
    };
    Ok(OAuth {
        token: text("token").map(Secret::new),
        expiry: get(&state, "expiry").and_then(expiry),
        refresh_token: Secret::new(need("_refresh_token")?),
        client_id: need("_client_id")?,
        client_secret: Secret::new(need("_client_secret")?),
        token_uri: text("_token_uri").unwrap_or_else(|| TOKEN_URI.to_owned()),
        scopes,
    })
}

fn get<'a>(state: &'a BTreeMap<HashableValue, Value>, key: &str) -> Option<&'a Value> {
    state.get(&HashableValue::String(key.to_owned()))
}

fn expiry(value: &Value) -> Option<i64> {
    let Value::Tuple(args) = value else { return None };
    let Some(Value::Bytes(b)) = args.first() else { return None };
    let [y0, y1, month, day, hour, minute, second, ..] = b[..] else { return None };
    let year = i64::from(u16::from_be_bytes([y0, y1]));
    let days = days_from_civil(year, i64::from(month), i64::from(day));
    Some(days * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second))
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const FIXTURE: &[u8] =
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../providers/gdrive/tests/fixtures/token.pickle"));

    #[test]
    fn google_auths_own_credentials_decode() {
        let oauth = read(FIXTURE, "token.pickle").unwrap();
        assert_eq!(oauth.token.as_ref().map(Secret::expose), Some("ya29.fake-access-token"));
        assert_eq!(oauth.refresh_token.expose(), "1//fake-refresh-token");
        assert_eq!(oauth.client_id, "fake-client.apps.googleusercontent.com");
        assert_eq!(oauth.client_secret.expose(), "fake-client-secret");
        assert_eq!(oauth.token_uri, "https://oauth2.googleapis.com/token");
        assert_eq!(oauth.scopes, ["https://www.googleapis.com/auth/drive"]);
        assert_eq!(oauth.expiry, Some(1_796_639_415));
    }

    #[test]
    fn a_truncated_pickle_names_the_file() {
        let Err(TaskError::Failed { key, args, .. }) = read(&FIXTURE[..300], "tokens/7.pickle") else {
            panic!("a truncated pickle was read")
        };
        assert_eq!(key, "dl_gdrive.bad_token");
        assert!(args.contains(&("file".to_owned(), "tokens/7.pickle".to_owned())));
    }

    proptest! {
        #[test]
        fn arbitrary_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..700)) {
            let _ = read(&bytes, "token.pickle");
        }
    }
}
