//! `/clone` of a MEGA file link into the user's account. `Mega::copy`: imports the file and exports a link; folder
//! links are refused.

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_tools::Host;
use rmlx_types::{
    Accept, CloneJob, Cloner, Content, Destination, Link, LinkKind, Provider, Source, TaskCtx, TaskError, Uploaded,
};

use crate::download::link::{self, Kind};
use crate::session::{Session, account, end, wait, wait_as};
use crate::upload::no_account;

pub(crate) fn cloner(_host: &Host) -> Arc<dyn Cloner> {
    Arc::new(Mega)
}

#[derive(Debug)]
struct Mega;

impl Provider for Mega {
    fn id(&self) -> &str {
        "mega"
    }
}

#[async_trait]
impl Cloner for Mega {
    fn accepts(&self, source: &Source, dest: &Destination) -> Accept {
        match (source, dest) {
            (Source::MegaLink(_), Destination::Mega) => Accept::Yes(1),
            _ => Accept::No,
        }
    }

    async fn copy(&self, job: &CloneJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let Source::MegaLink(source) = &job.source else {
            return Err(TaskError::failed("registry.none_accepts", "not a MEGA link"));
        };
        let source = source.expose();
        match link::kind(source).ok_or_else(crate::download::not_mega)? {
            Kind::Folder { .. } => return Err(TaskError::failed("tg_mega.no_folder_clone", "a folder link")),
            Kind::File => {}
        }
        let (email, password) = account(|key| ctx.settings.own_value(key)).ok_or_else(no_account)?;
        let session = Session::open(&ctx.folder, "clone").await?;
        crate::download::engine(&session, ctx)?;
        let made = async {
            let api = session.api()?;
            wait_as(ctx, "tg_mega.login_failed", api.login(&email, password.expose())).await?;
            wait_as(ctx, "tg_mega.fetch_failed", api.fetch_nodes()).await?;
            let root = api.root().map_err(|e| TaskError::failed("tg_mega.no_account_root", e.to_string()))?;
            let handle = wait_as(ctx, "tg_mega.import_failed", api.import_file_link(source, root.handle)).await?;
            let node = api.node(handle).map_err(|e| TaskError::failed("tg_mega.import_failed", e.to_string()))?;
            ctx.progress.update_detail(|d| d.name.clone_from(&node.name));
            let url = wait(ctx, api.export(handle)).await?;
            Ok::<_, TaskError>((node, url))
        }
        .await;
        end(session, true).await;
        let (node, url) = made?;
        let size = u64::try_from(node.size).ok();
        Ok(Uploaded {
            links: vec![Link { name: node.name, url, kind: LinkKind::Mega, size }],
            content: Some(Content::Mime("application/octet-stream".into())),
            file_count: 1,
            ..Uploaded::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use rmlx_testkit::Env;
    use rmlx_types::{Authority, CloneJob, Cloner, Destination, Origin, Role, Secret, Source, TaskError, UserId};

    use super::Mega;

    #[tokio::test]
    async fn a_folder_link_clone_is_refused() {
        let env = Env::start().await.unwrap();
        let job = CloneJob {
            source: Source::MegaLink(Secret::new("https://mega.nz/folder/AbCd1234#key")),
            dest: Destination::Mega,
            opts: Default::default(),
            origin: Origin::Api { token: 0 },
            owner: UserId(0),
            role: Role::Owner,
            authority: Authority::ALL,
        };
        let err = Mega.copy(&job, &env.ctx()).await.unwrap_err();
        assert!(matches!(&err, TaskError::Failed { key, .. } if key == "tg_mega.no_folder_clone"), "{err:?}");
    }
}
