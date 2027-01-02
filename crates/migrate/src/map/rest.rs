//! Keeps RSS, streams and playlists whole in `legacy` for `adopt`, and only lists WZML-X's Python plugins. `import`:
//! does it.

use bson::Document;

use super::{Ctx, id_text};
use crate::{MigrateError, Wzmlx};

pub(crate) async fn import(ctx: &mut Ctx, wzmlx: &Wzmlx) -> Result<(), MigrateError> {
    for (source, phase) in [("rss", "Phase 8"), ("streams", "Phase 9"), ("playlists", "Phase 9")] {
        for doc in wzmlx.docs(&format!("{source}.{}", ctx.id)) {
            let Some(id) = id_text(doc) else { continue };
            let mut doc: Document = doc.clone();
            doc.remove("_id");
            ctx.report.kept_whole(source, phase);
            ctx.save_legacy(source, &id, doc).await?;
        }
    }
    for plugin in wzmlx.docs(&format!("plugins.{}", ctx.id)).iter().filter_map(id_text) {
        ctx.report.note(format!("WZML-X plugin `{plugin}` isn't imported: install it again from the RMLX index"));
    }
    Ok(())
}
