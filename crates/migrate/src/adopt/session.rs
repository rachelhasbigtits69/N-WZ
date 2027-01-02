//! Carries WZML-X's sealed `USER_SESSION` over unchanged. `record`: the vault record, or `None` for anything not
//! sealed, which stays in `legacy`.

use bson::Bson;
use rmlx_engine::crypto::sealed::Record;
use rmlx_types::OptionValue;

pub(crate) fn record(value: &Bson) -> Option<OptionValue> {
    let record: Record = bson::from_bson(value.clone()).ok()?;
    serde_json::to_string(&record).ok().map(OptionValue::Str)
}
