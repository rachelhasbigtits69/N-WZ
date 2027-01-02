//! Linkgrabber calls of the JDownloader local API (`/linkgrabberv2`). `add_links`: adds links without autostart;
//! `add_container`, `add_dlc`: add container content as base64; `is_collecting`, `query_packages`, `query_links`:
//! watch the grabber; `move_to_downloadlist`, `set_download_directory`: hand packages over; `remove_links`,
//! `clear_list`, `rename_link`, `rename_package`: edit them.

use serde_json::json;

use super::{Api, ApiError, Link, LinkQuery, Package, PackageQuery, ids, query_param};

#[derive(Debug)]
pub(crate) struct AddLinks {
    pub(crate) links: String,
    pub(crate) deep_decrypt: bool,
    pub(crate) auto_extract: bool,
    pub(crate) overwrite_packagizer_rules: bool,
}

#[derive(Debug)]
pub(crate) struct Linkgrabber<'a>(pub(super) &'a Api);

impl Linkgrabber<'_> {
    pub(crate) async fn add_links(&self, add: AddLinks) -> Result<(), ApiError> {
        let param = json!({
            "autostart": false,
            "autoExtract": add.auto_extract,
            "links": add.links,
            "deepDecrypt": add.deep_decrypt,
            "overwritePackagizerRules": add.overwrite_packagizer_rules,
        });
        self.0.call("/linkgrabberv2/addLinks", vec![param]).await?;
        Ok(())
    }

    pub(crate) async fn add_container(&self, kind: &str, content: &str) -> Result<(), ApiError> {
        self.0.call("/linkgrabberv2/addContainer", vec![json!(kind), json!(content)]).await?;
        Ok(())
    }

    pub(crate) async fn add_dlc(&self, bytes: &[u8]) -> Result<(), ApiError> {
        use base64::Engine as _;
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        self.add_container("DLC", &format!("data:;base64,{encoded}")).await
    }

    pub(crate) async fn is_collecting(&self) -> Result<bool, ApiError> {
        self.0.call_as("/linkgrabberv2/isCollecting", vec![]).await
    }

    pub(crate) async fn clear_list(&self) -> Result<(), ApiError> {
        self.0.call("/linkgrabberv2/clearList", vec![]).await?;
        Ok(())
    }

    pub(crate) async fn query_packages(&self, query: &PackageQuery) -> Result<Vec<Package>, ApiError> {
        self.0.call_as("/linkgrabberv2/queryPackages", vec![query_param(query)?]).await
    }

    pub(crate) async fn query_links(&self, query: &LinkQuery) -> Result<Vec<Link>, ApiError> {
        self.0.call_as("/linkgrabberv2/queryLinks", vec![query_param(query)?]).await
    }

    pub(crate) async fn remove_links(&self, link_ids: &[i64], package_ids: &[i64]) -> Result<(), ApiError> {
        self.0.call("/linkgrabberv2/removeLinks", vec![ids(link_ids), ids(package_ids)]).await?;
        Ok(())
    }

    pub(crate) async fn move_to_downloadlist(&self, link_ids: &[i64], package_ids: &[i64]) -> Result<(), ApiError> {
        let params = vec![ids(link_ids), ids(package_ids)];
        self.0.call("/linkgrabberv2/moveToDownloadlist", params).await?;
        Ok(())
    }

    pub(crate) async fn set_download_directory(&self, dir: &str, package_ids: &[i64]) -> Result<(), ApiError> {
        self.0.call("/linkgrabberv2/setDownloadDirectory", vec![json!(dir), ids(package_ids)]).await?;
        Ok(())
    }

    pub(crate) async fn rename_link(&self, id: i64, name: &str) -> Result<(), ApiError> {
        self.0.call("/linkgrabberv2/renameLink", vec![json!(id), json!(name)]).await?;
        Ok(())
    }

    pub(crate) async fn rename_package(&self, id: i64, name: &str) -> Result<(), ApiError> {
        self.0.call("/linkgrabberv2/renamePackage", vec![json!(id), json!(name)]).await?;
        Ok(())
    }
}
