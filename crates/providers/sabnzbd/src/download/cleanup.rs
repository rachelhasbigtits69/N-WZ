//! Removes a task's job and category from SABnzbd when it ends. `Cleanup`: deletes files unless kept, in the
//! background if dropped; `set_id`: adds the job once known.

use std::sync::Arc;

use crate::download::api::Api;

#[derive(Debug)]
pub(crate) struct Cleanup {
    api: Arc<Api>,
    category: Option<String>,
    id: Option<String>,
}

impl Cleanup {
    pub(crate) fn new(api: Arc<Api>, category: &str) -> Self {
        Self { api, category: Some(category.to_owned()), id: None }
    }

    pub(crate) fn set_id(&mut self, id: &str) {
        self.id = Some(id.to_owned());
    }

    pub(crate) async fn remove(mut self, files: bool) {
        if let Some(category) = self.category.take() {
            remove(&self.api, self.id.as_deref(), &category, files).await;
        }
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(category) = self.category.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let (api, id) = (Arc::clone(&self.api), self.id.take());
            runtime.spawn(async move { remove(&api, id.as_deref(), &category, true).await });
        }
    }
}

async fn remove(api: &Api, id: Option<&str>, category: &str, files: bool) {
    if let Some(id) = id {
        if let Err(error) = api.delete_history(id, files).await {
            tracing::warn!(%error, "couldn't delete the job {id} from the history");
        }
        if let Err(error) = api.delete_job(id, files).await {
            tracing::warn!(%error, "couldn't delete the job {id} from the queue");
        }
    }
    if let Err(error) = api.delete_category(category).await {
        tracing::warn!(%error, "couldn't delete the category {category}");
    }
}
