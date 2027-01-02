//! The Telegram Login Widget's signed payload. `verify`: checks signature and age and returns the Telegram id.

use std::collections::BTreeMap;

use aws_lc_rs::digest::{SHA256, digest};

use super::init_data::signed;

const MAX: usize = 16;

#[must_use]
pub fn verify(fields: &[(String, String)], bot_token: &str, now: u64) -> Option<i64> {
    if fields.len() > MAX {
        return None;
    }
    let mut map = BTreeMap::new();
    for (key, value) in fields {
        if map.insert(key.clone(), value.clone()).is_some() {
            return None;
        }
    }
    let key = digest(&SHA256, bot_token.as_bytes());
    let fields = signed(map, key.as_ref(), now)?;
    fields.get("id")?.parse().ok()
}

#[cfg(test)]
mod tests {
    use crate::testing::BOT_TOKEN;

    const NOW: u64 = 1_700_000_000;

    fn fields(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect()
    }

    #[test]
    fn widget() {
        let ok = fields(&[
            ("id", "101"),
            ("first_name", "Owner"),
            ("username", "owner"),
            ("auth_date", "1699996400"),
            ("hash", "721797d4d2621fe744f751c9a4a8318f23e87be14de3a71b2feebab0af6d8a07"),
        ]);
        assert_eq!(super::verify(&ok, BOT_TOKEN, NOW), Some(101));

        let forged = fields(&[
            ("id", "101"),
            ("first_name", "Ownex"),
            ("username", "owner"),
            ("auth_date", "1699996400"),
            ("hash", "721797d4d2621fe744f751c9a4a8318f23e87be14de3a71b2feebab0af6d8a07"),
        ]);
        assert_eq!(super::verify(&forged, BOT_TOKEN, NOW), None);

        let other_bot = fields(&[
            ("id", "101"),
            ("first_name", "Owner"),
            ("username", "owner"),
            ("auth_date", "1699996400"),
            ("hash", "0d5f548a170e34265b69d04ff829bcd43889196766e3c3dbd8b0fb7102731143"),
        ]);
        assert_eq!(super::verify(&other_bot, BOT_TOKEN, NOW), None);

        let old = fields(&[
            ("id", "101"),
            ("first_name", "Owner"),
            ("username", "owner"),
            ("auth_date", "1699910000"),
            ("hash", "4eb4ed572fce8a1867539495c2784fe68dd551a82c243f5590cb5c98bb4631c5"),
        ]);
        assert_eq!(super::verify(&old, BOT_TOKEN, NOW), None);
    }
}
