//! The WebUI `search` calls: `search_plugins`, `install_plugins`, `uninstall_plugins`, and one search run through
//! `search_start`, `search_running`, `search_results`, `search_delete`.

use serde::Deserialize;

use super::{Api, ApiError, Form, parse};

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Plugin {
    name: String,
    enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct SearchResult {
    pub descr_link: String,
    pub file_name: String,
    pub file_size: i64,
    pub file_url: String,
    pub nb_leechers: i64,
    pub nb_seeders: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(crate) struct SearchResults {
    pub results: Vec<SearchResult>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Started {
    id: u64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Status {
    id: u64,
    status: String,
}

impl Api {
    pub(crate) async fn search_plugins(&self) -> Result<Vec<String>, ApiError> {
        let plugins: Vec<Plugin> = parse(&self.get("search/plugins", &[]).await?)?;
        Ok(plugins.into_iter().filter(|p| p.enabled).map(|p| p.name).collect())
    }

    pub(crate) async fn install_plugins(&self, urls: &[String]) -> Result<(), ApiError> {
        self.post("search/installPlugin", &Form::of(&[("sources", &urls.join("|"))])).await.map(drop)
    }

    pub(crate) async fn uninstall_plugins(&self, names: &[String]) -> Result<(), ApiError> {
        self.post("search/uninstallPlugin", &Form::of(&[("names", &names.join("|"))])).await.map(drop)
    }

    pub(crate) async fn search_start(&self, pattern: &str, plugins: &str) -> Result<u64, ApiError> {
        let form = Form::of(&[("pattern", pattern), ("plugins", plugins), ("category", "all")]);
        let started: Started = parse(&self.post("search/start", &form).await?)?;
        Ok(started.id)
    }

    pub(crate) async fn search_running(&self, id: u64) -> Result<bool, ApiError> {
        let statuses: Vec<Status> = parse(&self.post("search/status", &Form::of(&[("id", &id.to_string())])).await?)?;
        Ok(statuses.iter().any(|s| s.id == id && s.status == "Running"))
    }

    pub(crate) async fn search_results(&self, id: u64, limit: u32) -> Result<SearchResults, ApiError> {
        let form = Form::of(&[("id", &id.to_string()), ("limit", &limit.to_string())]);
        parse(&self.post("search/results", &form).await?)
    }

    pub(crate) async fn search_delete(&self, id: u64) -> Result<(), ApiError> {
        self.post("search/delete", &Form::of(&[("id", &id.to_string())])).await.map(drop)
    }
}
