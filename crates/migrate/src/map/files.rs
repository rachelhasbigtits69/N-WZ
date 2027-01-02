//! Imports stored files. `bot`: the bot's files, skipping the Python config and empty ones; `user`: a user's four file
//! names; `bytes`: binary or text content; `import`: saves them.

use bson::Bson;
use rmlx_types::UserId;

use super::Ctx;
use crate::{MigrateError, Wzmlx};

pub(crate) fn bot(wzmlx: &Wzmlx, id: &str) -> Vec<(String, Vec<u8>)> {
    let docs = wzmlx.settings("files", id);
    docs.into_iter()
        .flatten()
        .map(|(key, value)| (key.replace("__", "."), bytes(&value)))
        .filter_map(|(name, bytes)| Some((name, bytes.filter(|b| !b.is_empty())?)))
        .filter(|(name, _)| name != "config.py")
        .collect()
}

pub(crate) fn user(user: UserId) -> [(&'static str, String); 4] {
    let user = user.0;
    [
        ("THUMBNAIL", format!("thumbnails/{user}.jpg")),
        ("RCLONE_CONFIG", format!("rclone/{user}.conf")),
        ("TOKEN_PICKLE", format!("tokens/{user}.pickle")),
        ("USER_COOKIE_FILE", format!("cookies/{user}.txt")),
    ]
}

pub(crate) fn bytes(value: &Bson) -> Option<Vec<u8>> {
    match value {
        Bson::Binary(binary) => Some(binary.bytes.clone()),
        Bson::String(text) => Some(text.as_bytes().to_vec()),
        _ => None,
    }
}

pub(crate) async fn import(ctx: &mut Ctx, files: Vec<(String, Vec<u8>)>) -> Result<(), MigrateError> {
    for (name, bytes) in files {
        ctx.store.put_file(&name, &bytes).await?;
        ctx.report.count("stored files");
    }
    Ok(())
}
