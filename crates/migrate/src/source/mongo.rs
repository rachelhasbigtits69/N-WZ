//! `from_mongo`: loads the `wzmlx` MongoDB database's settings and this bot's collections.

use std::collections::BTreeMap;

use bson::Document;

use super::Wzmlx;
use crate::MigrateError;

impl Wzmlx {
    pub async fn from_mongo(url: &str, ids: &[String]) -> Result<Self, MigrateError> {
        let client = mongodb::Client::with_uri_str(url).await?;
        let db = client.database("wzmlx");
        let mut out = BTreeMap::new();
        for name in db.list_collection_names().await? {
            let ours = ids.iter().any(|id| name.strip_suffix(id.as_str()).is_some_and(|rest| rest.ends_with('.')));
            if !name.starts_with("settings.") && !ours {
                continue;
            }
            let mut cursor = db.collection::<Document>(&name).find(Document::new()).await?;
            let mut docs = Vec::new();
            while cursor.advance().await? {
                docs.push(cursor.deserialize_current()?);
            }
            out.insert(name, docs);
        }
        Ok(Self(out))
    }
}
