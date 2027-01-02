//! Finds which WZML-X data is this bot's. `partition`: the hashed partition id; `locate`: that, else the plain bot id.

use sha2::{Digest, Sha256};

use crate::Wzmlx;

#[must_use]
pub fn partition(bot: &str) -> String {
    let hash = Sha256::digest([b"wzmlx_v3_db_partition_salt".as_slice(), bot.as_bytes()].concat());
    let hex: String = hash.iter().take(12).map(|byte| format!("{byte:02x}")).collect();
    format!("p_{hex}")
}

pub(crate) fn locate(wzmlx: &Wzmlx, bot: &str) -> Option<String> {
    [partition(bot), bot.to_owned()].into_iter().find(|id| wzmlx.has(id))
}
