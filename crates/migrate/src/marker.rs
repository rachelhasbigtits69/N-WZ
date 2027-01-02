//! The `legacy/import` marker, written `started` before the first write and `done` after the last. `read`, `write`:
//! the marker; `empty`: whether the database holds nothing; `clear`: removes what a stopped import wrote.

use rmlx_store::{Collection, Identity, Store};
use serde_json::json;

use crate::map::files;
use crate::{MigrateError, Wzmlx};

pub(crate) const KEY: &str = "import";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Marker {
    Absent,
    Started,
    Done,
}

pub(crate) async fn read(store: &dyn Store) -> Result<Marker, MigrateError> {
    let doc = store.get(Collection::Legacy, KEY).await?;
    Ok(match doc.as_ref().and_then(|doc| doc.get("import")?.as_str()) {
        Some("done") => Marker::Done,
        Some(_) => Marker::Started,
        None => Marker::Absent,
    })
}

pub(crate) async fn write(store: &dyn Store, marker: Marker) -> Result<(), MigrateError> {
    let state = if marker == Marker::Done { "done" } else { "started" };
    Ok(store.put(Collection::Legacy, KEY, &json!({ "import": state })).await?)
}

pub(crate) async fn empty(store: &dyn Store) -> Result<bool, MigrateError> {
    for collection in Collection::ALL {
        if !store.list(collection).await?.is_empty() {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) async fn clear(store: &dyn Store, wzmlx: &Wzmlx, id: &str) -> Result<(), MigrateError> {
    let mut names: Vec<String> = files::bot(wzmlx, id).into_iter().map(|(name, _)| name).collect();
    for identity in store.load_all::<Identity>().await? {
        names.extend(files::user(identity.user).into_iter().map(|(_, name)| name));
    }
    for name in names {
        store.delete_file(&name).await?;
    }
    for collection in Collection::ALL {
        for (key, _) in store.list(collection).await? {
            store.delete(collection, &key).await?;
        }
    }
    Ok(())
}
