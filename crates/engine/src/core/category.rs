//! `/category` and `-gc`: a mirror's Drive destination by name. `category`: may this caller change a waiting or
//! downloading task's; `set_category`: sets folder and index, rechecked as at submit against the task owner's rights;
//! `category_dest`: where a name leads, or the names to choose from, each folder once; `mirror_dest`: a mirror's
//! destination where nobody can be asked, from `-gc`, `-up` or the user's default.

use std::sync::Arc;

use rmlx_types::{
    Actor, ChatRef, Destination, FileSet, OptionValue, Role, Settings as _, State, TaskId, TaskSpec, UploadJob, UserId,
};

use super::select::refused;
use super::tasks::TaskMode;
use super::{Core, CoreError};
use crate::access::borrowed;
use crate::access::gates::{Refusal, switches};
use crate::args::link::is_gdrive_id;
use crate::runtime::files::Lookup;

impl Core {
    pub async fn category(&self, actor: &Actor, chat: Option<ChatRef>, id: TaskId) -> Result<(), CoreError> {
        self.category_task(actor, chat, id).await.map(drop)
    }

    async fn category_task(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        id: TaskId,
    ) -> Result<(TaskSpec, Role), CoreError> {
        let (spec, role, state) = self.task_for(actor, chat, id).await?;
        switches::command("gdrive", &*self.config).map_err(CoreError::Refused)?;
        if !matches!(state, State::QueuedDownload | State::Downloading) {
            return Err(refused("tg_select.not_downloading"));
        }
        if TaskMode::of(&spec.dest) == TaskMode::Leech {
            return Err(refused("tg_select.cannot_change"));
        }
        Ok((spec, role))
    }

    pub async fn category_dest(
        &self,
        user: UserId,
        category: &str,
    ) -> Result<Result<Destination, Vec<(String, Destination)>>, CoreError> {
        let own = self.config.user(user).await?;
        let text = |key| match own.get(key) {
            Some(OptionValue::Str(value)) => value.trim().to_owned(),
            _ => String::new(),
        };
        let drive = |id: &str, index: &str| Destination::GDrive {
            id: (!id.is_empty()).then(|| id.to_owned()),
            index: (!index.is_empty()).then(|| index.to_owned()),
        };
        let default = drive(&text("GDRIVE_ID"), &text("INDEX_URL"));
        match category {
            "gdl" => return Ok(Ok(Destination::Named(category.into()))),
            "gd" => return Ok(Ok(default)),
            _ => {}
        }
        if let Some((id, index)) = category.split_once('|') {
            return Ok(Ok(drive(id, index)));
        }
        if is_gdrive_id(category) {
            return Ok(Ok(drive(category, "")));
        }
        let mut all = vec![("Default".to_owned(), default.clone())];
        all.extend(self.categories(user).await?.into_iter().map(|c| (c.name, drive(&c.drive_id, &c.index))));
        match all.iter().position(|(name, _)| name == category) {
            Some(at) => Ok(Ok(all.swap_remove(at).1)),
            None => {
                all.retain(|(name, dest)| name == "Default" || *dest != default);
                Ok(Err(all))
            }
        }
    }

    pub async fn mirror_dest(
        &self,
        user: UserId,
        dest: Destination,
        up: bool,
        category: Option<&str>,
    ) -> Result<Destination, CoreError> {
        let refused = |key, args: &[(&'static str, String)]| Err(CoreError::Refused(Refusal::new(key, args)));
        match (category, dest) {
            (_, dest @ (Destination::YouTube | Destination::Hosts(_))) => Ok(dest),
            (Some(category), _) => match self.category_dest(user, category).await? {
                Ok(Destination::Named(_)) => refused("gate.category_picker", &[]),
                Ok(dest) => Ok(dest),
                Err(all) => {
                    let names: Vec<_> = all.into_iter().map(|(name, _)| name).collect();
                    refused("gate.unknown_category", &[("name", category.to_owned()), ("names", names.join(", "))])
                }
            },
            (None, Destination::GDrive { id: None, index: None }) if !up => self.default_upload(user).await,
            (None, dest) => Ok(dest),
        }
    }

    pub async fn set_category(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        id: TaskId,
        drive: Option<String>,
        index: Option<String>,
    ) -> Result<(), CoreError> {
        let (mut spec, role) = self.category_task(actor, chat, id).await?;
        let (old_drive, old_index) = match spec.dest {
            Destination::GDrive { id, index } => (id, index),
            _ => (None, None),
        };
        spec.dest = Destination::GDrive { id: drive.or(old_drive), index: index.or(old_index) };
        let settings = self.config.user(spec.owner).await?;
        borrowed::own_tokens(&mut spec, &settings);
        let drives = self.shared_drives(&spec, role).await;
        borrowed::destination(&spec, role, &*self.config, &drives).map_err(CoreError::Refused)?;
        let uploader = self.uploaders.uploader(&spec)?;
        let job = UploadJob::new(&spec, role, FileSet::default(), String::new(), false);
        let settings = Some(Arc::new(settings) as _);
        let stored = Lookup { store: Arc::clone(&self.tasks.store), owner: spec.owner, settings };
        uploader.preflight(&job, &stored).await.map_err(CoreError::Upload)?;
        if self.set_dest(id, spec.dest) { Ok(()) } else { Err(CoreError::NoTask) }
    }
}
