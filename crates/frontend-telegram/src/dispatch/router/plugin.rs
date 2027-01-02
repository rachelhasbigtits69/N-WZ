//! Runs plugin commands through their role's door. `run_plugin`: reads any replied file, sends pending text, then the
//! reply; `rendered`: builds the reply; `open_menu`: makes its buttons the owner's menu; `area`: interns a plugin id;
//! `PluginError`: what failed.

mod file;
pub(crate) mod markup;
pub(super) mod press;
mod reply;

use std::collections::HashSet;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use rmlx_types::{Command as Plugin, Invocation, Reply, TaskError, UserId};
use thiserror::Error;
use tracing::warn;

use self::markup::{ForeignButton, plugin_reply};
use super::caller;
use crate::client::transport::{Message, MessageRef, TransportError};
use crate::dispatch::callback::Menu;
use crate::dispatch::handler::Ctx;
use crate::ui::menu::MENU_LIFE;
use crate::ui::render::{self, Photo, Rendered};

#[derive(Debug, Error)]
enum PluginError {
    #[error(transparent)]
    Run(#[from] TaskError),
    #[error(transparent)]
    Button(#[from] ForeignButton),
    #[error("its file: {0}")]
    Refused(String),
    #[error("its file: {0}")]
    File(#[from] std::io::Error),
    #[error(transparent)]
    Transport(#[from] TransportError),
}

impl PluginError {
    const fn key(&self) -> &'static str {
        match self {
            Self::Button(_) | Self::Refused(_) => "tg_router.plugin_refused",
            _ => "tg_router.plugin_failed",
        }
    }
}

fn area(id: &str) -> &'static str {
    static AREAS: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Mutex::default);
    let mut areas = AREAS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(area) = areas.get(id) {
        return area;
    }
    let area: &'static str = Box::leak(id.into());
    areas.insert(area);
    area
}

fn open_menu(ctx: &Ctx, at: MessageRef, plugin: &str, owner: UserId, rendered: &Rendered) {
    if rendered.keyboard().is_empty() {
        ctx.menus.close(at.chat.chat, at.id);
    } else {
        let menu = Menu { area: area(plugin), owner: Some(owner), expires: ctx.clock.now() + MENU_LIFE };
        ctx.menus.open(at.chat.chat, at.id, menu);
    }
}

async fn rendered(ctx: &Ctx, plugin: &dyn Plugin, reply: &Reply) -> Result<Rendered, PluginError> {
    let rendered = plugin_reply(plugin.id(), reply, plugin.spec().ai)?;
    if let Some(path) = &reply.file {
        let (name, data) = file::read(ctx, path).await?;
        return Ok(rendered.document(name, data));
    }
    Ok(match &reply.photo {
        Some(url) => rendered.photo(Photo::Url(url.clone())),
        None => rendered,
    })
}

pub(super) async fn run_plugin(ctx: Arc<Ctx>, message: Message, sender: i64, plugin: Arc<dyn Plugin>, args: String) {
    let Some((actor, tr)) = caller(&ctx, sender).await else { return };
    let (at, id, spec) = (message.at, plugin.id().to_owned(), plugin.spec());
    if let Err(error) = ctx.core.allow_role(&actor, Some(at.chat), spec.role, &spec.name).await {
        if let Err(error) = ctx.transport.send(at.chat, Some(at.id), &render::error(&tr, &error)).await {
            warn!(%error, plugin = id, "plugin refusal");
        }
        return;
    }
    let replied_file = spec.attachment.is_some() && message.reply.as_ref().is_some_and(|r| r.file.is_some());
    let works = !spec.needs_input || !args.trim().is_empty() || replied_file;
    let pending = reply::pending(&ctx, at, spec.pending.as_deref().filter(|_| works)).await;
    let answer = async {
        let attached = match spec.attachment {
            Some(limits) => file::attachment(&ctx, &message, limits).await?,
            None => None,
        };
        let (folder, attachment) = attached.unzip();
        let reply = plugin.run(Invocation { actor, args, attachment }).await;
        if let Some(folder) = folder
            && let Err(error) = tokio::fs::remove_dir_all(&folder).await
        {
            warn!(%error, plugin = id, "plugin attachment");
        }
        rendered(&ctx, &*plugin, &reply?).await
    };
    let answer = answer.await.unwrap_or_else(|error| {
        warn!(%error, plugin = id, "plugin command");
        Rendered::from(tr.get(error.key(), &[("plugin", &id)]))
    });
    match reply::deliver(&ctx, at, pending, &answer).await {
        Ok(sent) => open_menu(&ctx, sent, &id, actor.user, &answer),
        Err(error) => warn!(%error, plugin = id, "plugin reply"),
    }
}

#[cfg(test)]
mod tests;
