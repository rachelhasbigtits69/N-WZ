//! Download-list calls of the JDownloader local API (`/downloadsV2`). `query_packages`, `query_links`: list what
//! matches a query; `remove_links`: drops links and packages; `rename_link`: renames one link; `force_download`:
//! starts links regardless of the queue.

use serde_json::json;

use super::{Api, ApiError, Link, LinkQuery, Package, PackageQuery, ids, query_param};

#[derive(Debug)]
pub(crate) struct Downloads<'a>(pub(super) &'a Api);

impl Downloads<'_> {
    pub(crate) async fn query_packages(&self, query: &PackageQuery) -> Result<Vec<Package>, ApiError> {
        self.0.call_as("/downloadsV2/queryPackages", vec![query_param(query)?]).await
    }

    pub(crate) async fn query_links(&self, query: &LinkQuery) -> Result<Vec<Link>, ApiError> {
        self.0.call_as("/downloadsV2/queryLinks", vec![query_param(query)?]).await
    }

    pub(crate) async fn remove_links(&self, link_ids: &[i64], package_ids: &[i64]) -> Result<(), ApiError> {
        self.0.call("/downloadsV2/removeLinks", vec![ids(link_ids), ids(package_ids)]).await?;
        Ok(())
    }

    pub(crate) async fn rename_link(&self, id: i64, name: &str) -> Result<(), ApiError> {
        self.0.call("/downloadsV2/renameLink", vec![json!(id), json!(name)]).await?;
        Ok(())
    }

    pub(crate) async fn force_download(&self, link_ids: &[i64], package_ids: &[i64]) -> Result<(), ApiError> {
        self.0.call("/downloadsV2/forceDownload", vec![ids(link_ids), ids(package_ids)]).await?;
        Ok(())
    }
}
