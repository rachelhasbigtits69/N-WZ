//! An uploader plugin as an `Uploader`, taking `Destination::Ext` that names it. `destination`: a lone `path` as text,
//! other params as JSON; `upload`: hands over task files read-only and reports progress from their counts.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_plugin_api::host::types as wit;
use rmlx_plugin_api::host::uploader::UploaderPre;
use rmlx_types::{
    Accept, Content, Destination, OptionValue, Provider, TaskCtx, TaskError, UploadJob, Uploaded, Uploader,
};

use super::convert::{answer, hand_over, link};
use super::{for_task, name};
use crate::runtime::Plugin;

const DESTINATION: &str = "path";

fn destination(params: &BTreeMap<String, OptionValue>) -> Option<String> {
    match params.iter().next()? {
        (key, OptionValue::Str(path)) if key == DESTINATION && params.len() == 1 => Some(path.clone()),
        _ => serde_json::to_string(params).ok(),
    }
}

#[derive(Debug)]
pub struct PluginUploader {
    plugin: Arc<Plugin>,
}

impl PluginUploader {
    #[must_use]
    pub fn new(plugin: Arc<Plugin>) -> Self {
        Self { plugin }
    }
}

impl Provider for PluginUploader {
    fn id(&self) -> &str {
        name(&self.plugin)
    }

    fn plugin(&self) -> bool {
        true
    }
}

#[async_trait]
impl Uploader for PluginUploader {
    fn accepts(&self, dest: &Destination) -> Accept {
        match dest {
            Destination::Ext { provider, .. } if provider == self.id() => Accept::Yes(1),
            _ => Accept::No,
        }
    }

    async fn upload(&self, job: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let destination = match &job.dest {
            Destination::Ext { params, .. } => destination(params),
            _ => None,
        };
        let call = self.plugin.call(for_task(ctx), |mut store, pre| async move {
            let files = hand_over(store.data_mut(), &job.files.files)?;
            let upload = wit::UploadJob { files, name: job.name.clone(), destination };
            let plugin = UploaderPre::new(pre)?.instantiate_async(&mut store).await?;
            plugin.call_upload(&mut store, &upload).await
        });
        let uploaded = answer(call.await)?;
        let files = &job.files.files;
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let folders: BTreeSet<_> = files
            .iter()
            .flat_map(|file| file.path.strip_prefix(&job.files.base).unwrap_or(&file.path).ancestors().skip(1))
            .filter(|folder| folder.components().count() > 1)
            .collect();
        let single = files.len() == 1 && files[0].path.parent().is_none_or(|parent| parent == job.files.base);
        Ok(Uploaded {
            links: uploaded.links.into_iter().map(link).collect(),
            content: (!single).then_some(Content::Folder),
            file_count: count(files.len()),
            folder_count: count(folders.len()),
            path: uploaded.path,
            ..Uploaded::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lone_path_is_text_and_other_params_are_json() {
        let path = BTreeMap::from([("path".to_owned(), OptionValue::Str("a/b".into()))]);
        assert_eq!(destination(&path).as_deref(), Some("a/b"));
        assert_eq!(destination(&BTreeMap::new()), None);
        let keys = BTreeMap::from([
            ("GOFILE_TOKEN".to_owned(), OptionValue::Str("t".into())),
            ("GOFILE_AUTO_CREATE_FOLDER".to_owned(), OptionValue::Bool(true)),
        ]);
        assert_eq!(destination(&keys).as_deref(), Some(r#"{"GOFILE_AUTO_CREATE_FOLDER":true,"GOFILE_TOKEN":"t"}"#));
    }
}
