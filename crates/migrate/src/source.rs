//! WZML-X's documents by collection, read only. `Wzmlx`: the loaded data; `from_fixture`: from an Extended JSON dump;
//! `docs`, `settings`, `names`, `has`: lookups; `id_text`: a document's id as text.

#[cfg(feature = "mongo")]
mod mongo;

use std::collections::BTreeMap;

use bson::{Bson, Document};

use crate::MigrateError;

#[derive(Debug, Clone, Default)]
pub struct Wzmlx(BTreeMap<String, Vec<Document>>);

impl Wzmlx {
    pub fn from_fixture(text: &str) -> Result<Self, MigrateError> {
        let bad = |what: &str| MigrateError::Source(what.to_owned());
        let json: serde_json::Value = serde_json::from_str(text).map_err(|e| bad(&e.to_string()))?;
        let Ok(Bson::Document(dump)) = Bson::try_from(json) else { return Err(bad("not a document of collections")) };
        let mut out = BTreeMap::new();
        for (name, docs) in dump {
            let Bson::Array(docs) = docs else { return Err(bad(&format!("{name} isn't a list"))) };
            let docs = docs.into_iter().map(|doc| match doc {
                Bson::Document(doc) => Ok(doc),
                _ => Err(bad(&format!("{name} holds a value that isn't a document"))),
            });
            let docs = docs.collect::<Result<_, _>>()?;
            out.insert(name, docs);
        }
        Ok(Self(out))
    }

    #[cfg(test)]
    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    pub(crate) fn docs(&self, collection: &str) -> &[Document] {
        self.0.get(collection).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn settings(&self, name: &str, id: &str) -> Option<Document> {
        let mut doc =
            self.docs(&format!("settings.{name}")).iter().find(|doc| id_text(doc) == Some(id.into()))?.clone();
        doc.remove("_id");
        Some(doc)
    }

    pub(crate) fn has(&self, id: &str) -> bool {
        self.0.iter().any(|(name, docs)| match name.strip_prefix("settings.") {
            Some(_) => docs.iter().any(|doc| id_text(doc) == Some(id.into())),
            None => name.strip_suffix(id).is_some_and(|rest| rest.ends_with('.')) && !docs.is_empty(),
        })
    }
}

pub(crate) fn id_text(doc: &Document) -> Option<String> {
    match doc.get("_id")? {
        Bson::String(text) => Some(text.clone()),
        Bson::Int32(n) => Some(n.to_string()),
        Bson::Int64(n) => Some(n.to_string()),
        _ => None,
    }
}
