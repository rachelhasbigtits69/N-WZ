//! Checks Telegram's signed WebApp `initData`. `verify`: returns the signed user id; `signed`: the HMAC and 24-hour
//! age check shared with the Login Widget, compared in constant time; `viewer`: builds a `Viewer` from the header,
//! auditing failures; `decode`, `hex`: parsing helpers.

use std::collections::BTreeMap;
use std::net::IpAddr;

use aws_lc_rs::hmac::{HMAC_SHA256, Key};
use axum::http::HeaderValue;
use axum::http::StatusCode;
use percent_encoding::percent_decode_str;
use rmlx_types::{Actor, OptionValue, Surface};
use serde::Deserialize;

use super::Viewer;
use crate::state::Web;

pub const HEADER: &str = "x-telegram-init-data";

const MAX_AGE: u64 = 86_400;

#[derive(Deserialize)]
struct TelegramUser {
    id: i64,
}

fn decode(value: &str) -> Option<String> {
    percent_decode_str(&value.replace('+', " ")).decode_utf8().ok().map(|text| text.into_owned())
}

#[must_use]
pub fn verify(init_data: &str, bot_token: &str, now: u64) -> Option<i64> {
    if init_data.len() > 4096 {
        return None;
    }
    let mut fields: BTreeMap<String, String> = BTreeMap::new();
    for part in init_data.split('&') {
        let (key, value) = part.split_once('=')?;
        let key = decode(key)?;
        let value = decode(value)?;
        if fields.insert(key, value).is_some() {
            return None;
        }
    }
    let secret = aws_lc_rs::hmac::sign(&Key::new(HMAC_SHA256, b"WebAppData"), bot_token.as_bytes());
    let fields = signed(fields, secret.as_ref(), now)?;
    let user: TelegramUser = serde_json::from_str(fields.get("user")?).ok()?;
    Some(user.id)
}

pub(crate) fn signed(mut fields: BTreeMap<String, String>, key: &[u8], now: u64) -> Option<BTreeMap<String, String>> {
    let hash = hex(fields.remove("hash")?.as_str())?;
    let data_check_string = fields.iter().map(|(key, value)| format!("{key}={value}")).collect::<Vec<_>>().join("\n");
    aws_lc_rs::hmac::verify(&Key::new(HMAC_SHA256, key), data_check_string.as_bytes(), &hash).ok()?;
    let auth_date: u64 = fields.get("auth_date")?.parse().ok()?;
    if !auth_date.checked_add(MAX_AGE).is_some_and(|limit| now < limit) {
        return None;
    }
    Some(fields)
}

fn hex(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || text.bytes().any(|byte| !byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut hash = [0_u8; 32];
    for (i, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(hash)
}

pub(crate) async fn viewer(value: &HeaderValue, web: &Web, from: Option<IpAddr>) -> Result<Viewer, StatusCode> {
    let init_data = value.to_str().map_err(|_| StatusCode::UNAUTHORIZED)?;
    let Some(OptionValue::Str(bot_token)) = web.core.setting("BOT_TOKEN") else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    let now = web.clock.now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs());
    let Some(id) = verify(init_data, &bot_token, now) else {
        web.core.login_failed("init_data", &from.map_or_else(|| "unknown".to_owned(), |ip| ip.to_string())).await;
        return Err(StatusCode::UNAUTHORIZED);
    };
    match web.core.identify(id).await {
        Ok(user) => Ok(Viewer { actor: Actor { user, surface: Surface::Web }, csrf: None }),
        Err(e) => {
            tracing::warn!(error = %e, "initData: identifying the user failed");
            Err(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::{BOT_TOKEN, OWNER_INIT_DATA as OK};

    const NOW: u64 = 1_700_000_000;
    const OTHER: &str = "query_id=AAHdF6IQAAAAAN0XohDhrOrc&user=%7B%22id%22%3A101%2C%22first_name%22%3A%22Owner%22%2C%22username%22%3A%22owner%22%7D&auth_date=1699996400&hash=f561450e821cb598f244a206b11858e14f0883de4ebb08ac384c5e07b138fd65";
    const OLD: &str = "query_id=AAHdF6IQAAAAAN0XohDhrOrc&user=%7B%22id%22%3A101%2C%22first_name%22%3A%22Owner%22%2C%22username%22%3A%22owner%22%7D&auth_date=1699910000&hash=294f73542b3ec95286179ee2edbb345b1581d1946222478ee7fa3189a310e89b";

    #[test]
    fn init_data() {
        assert_eq!(super::verify(OK, BOT_TOKEN, NOW), Some(101));
        let tampered = OK.replace("Owner", "Ownex");
        assert_eq!(super::verify(&tampered, BOT_TOKEN, NOW), None);
        assert_eq!(super::verify(OTHER, BOT_TOKEN, NOW), None);
        assert_eq!(super::verify(OLD, BOT_TOKEN, NOW), None);
    }
}
