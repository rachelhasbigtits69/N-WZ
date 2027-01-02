//! `rename`: applies the file selector's renames through qBittorrent, then reads the files back so later selection and
//! deletion use the new names.

use rmlx_types::{Rename, TaskCtx, TaskError};

use crate::Qbit;
use crate::api::Form;
use crate::failed;

pub(crate) const RENAMES: bool = true;

pub(crate) async fn rename(qbit: &Qbit, ctx: &TaskCtx, renames: &[Rename]) -> Result<(), TaskError> {
    let live = qbit.tasks.find(ctx.id)?;
    let api = qbit.daemon.api().await.ok_or_else(|| failed("qBittorrent isn't running"))?;
    let hash = live.hash();
    for r in renames {
        let path = if r.folder { "torrents/renameFolder" } else { "torrents/renameFile" };
        api.post(path, &Form::of(&[("hash", &hash), ("oldPath", &r.old), ("newPath", &r.new)]))
            .await
            .map_err(failed)?;
    }
    live.set_files(api.files(&hash).await.map_err(failed)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use rmlx_testkit::Env;
    use rmlx_types::{OptionValue, Rename, Settings, TorrentControl};
    use serde_json::json;

    use crate::Qbit;
    use crate::testing::Fake;

    use super::rename;

    struct NoSettings;

    impl Settings for NoSettings {
        fn get(&self, _: &str) -> Option<OptionValue> {
            None
        }
    }

    fn field(form: &str, name: &str) -> Option<String> {
        url::form_urlencoded::parse(form.as_bytes()).find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
    }

    #[tokio::test]
    async fn a_folder_rename_reaches_qbittorrent_and_the_files_read_back() {
        let (fake, env) = (Fake::start(), Env::start().await.unwrap());
        let (qbit, ctx) = (Qbit::fixed(fake.port, Duration::from_millis(50), Arc::new(NoSettings)), env.ctx());
        let entry = qbit.tasks.enter(ctx.id);
        entry.live.set_hash("h1");
        fake.files("h1", json!([{"index": 0, "name": "Movie/a.mkv", "size": 100, "priority": 1}]));
        let _session = qbit.daemon.connect().await.unwrap();
        rename(&qbit, &ctx, &[Rename { folder: true, old: "Movie".into(), new: "Film".into() }]).await.unwrap();
        let form = fake.called("torrents/renameFolder").await;
        assert_eq!(field(&form, "hash").as_deref(), Some("h1"));
        assert_eq!(
            (field(&form, "oldPath").as_deref(), field(&form, "newPath").as_deref()),
            (Some("Movie"), Some("Film"))
        );
        let files = qbit.files(&ctx).await.unwrap();
        assert_eq!(files.iter().map(|f| f.path.clone()).collect::<Vec<_>>(), [std::path::PathBuf::from("Film/a.mkv")]);
    }
}
