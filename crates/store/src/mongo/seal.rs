//! `MASTER_KEY` sealing on the way to MongoDB: whole documents of secret-holding collections and every file; local
//! copies stay clear. `doc`, `open_doc`, `file`, `open_file`: seal and open, flagging unsealed data for rewriting.

use mongodb::bson::spec::BinarySubtype;
use mongodb::bson::{Binary, Bson, to_bson};
use serde_json::Value;

use super::StoredFile;
use crate::{Collection, MasterKey, StoreError};

const SEALED: [Collection; 8] = [
    Collection::Settings,
    Collection::Users,
    Collection::Tasks,
    Collection::Rss,
    Collection::Legacy,
    Collection::Plugins,
    Collection::PluginKv,
    Collection::Audit,
];

fn record(collection: Collection, key: &str) -> String {
    format!("{}/{key}", collection.name())
}

fn binary(bytes: Vec<u8>) -> Binary {
    Binary { subtype: BinarySubtype::Generic, bytes }
}

pub(super) fn doc(
    master: Option<&MasterKey>,
    collection: Collection,
    key: &str,
    doc: &Value,
) -> Result<Bson, StoreError> {
    match master {
        Some(master) if SEALED.contains(&collection) => {
            let sealed = master.seal(&record(collection, key), &serde_json::to_vec(doc)?)?;
            Ok(Bson::Binary(binary(sealed)))
        }
        _ => Ok(to_bson(doc)?),
    }
}

pub(super) fn open_doc(
    master: Option<&MasterKey>,
    collection: Collection,
    key: &str,
    doc: Bson,
) -> Result<(Value, bool), StoreError> {
    match (doc, master) {
        (Bson::Binary(sealed), Some(master)) => {
            Ok((serde_json::from_slice(&master.open(&record(collection, key), &sealed.bytes)?)?, false))
        }
        (Bson::Binary(_), None) => Err(StoreError::Sealed(record(collection, key))),
        (doc, master) => Ok((doc.into_relaxed_extjson(), master.is_some() && SEALED.contains(&collection))),
    }
}

pub(super) fn file(master: Option<&MasterKey>, name: &str, bytes: &[u8]) -> Result<StoredFile, StoreError> {
    let (data, sealed) = match master {
        Some(master) => (master.seal(&format!("files/{name}"), bytes)?, true),
        None => (bytes.to_vec(), false),
    };
    Ok(StoredFile { name: name.to_owned(), data: binary(data), sealed })
}

pub(super) fn open_file(master: Option<&MasterKey>, file: StoredFile) -> Result<(Vec<u8>, bool), StoreError> {
    let record = format!("files/{}", file.name);
    match (file.sealed, master) {
        (true, Some(master)) => Ok((master.open(&record, &file.data.bytes)?, false)),
        (true, None) => Err(StoreError::Sealed(record)),
        (false, master) => Ok((file.data.bytes, master.is_some())),
    }
}
