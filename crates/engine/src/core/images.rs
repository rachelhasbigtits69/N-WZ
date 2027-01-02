//! `/addimage`, `/images` and the `IMG_SEARCH` runs, with a lock held across every `IMAGES` read-modify-write.
//! `add_image`, `remove_image`: edit the list, empty rather than unset; `search_images`: appends found links at start
//! and on setting changes.

use std::collections::HashSet;

use rmlx_types::{Actor, ChatRef, OptionValue, Role, Settings};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use super::{Core, CoreError};
use crate::images::search::{self, images};

static EDITS: Mutex<()> = Mutex::const_new(());

const SEARCH: [&str; 4] = ["USE_IMAGES", "IMG_SEARCH", "IMG_PAGE", "IMG_SOURCES"];

fn value(images: Vec<String>) -> Option<OptionValue> {
    Some(OptionValue::List(images.into_iter().map(OptionValue::Str).collect()))
}

impl Core {
    pub async fn add_image(&self, actor: &Actor, chat: Option<ChatRef>, image: String) -> Result<usize, CoreError> {
        let _edit = EDITS.lock().await;
        let mut all = images(&*self.config);
        all.push(image);
        let total = all.len();
        self.set_bot_setting(actor, chat, "IMAGES", value(all)).await?;
        Ok(total)
    }

    pub async fn remove_image(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        index: Option<usize>,
    ) -> Result<Vec<String>, CoreError> {
        let _edit = EDITS.lock().await;
        let mut all = images(&*self.config);
        match index {
            Some(i) if i < all.len() => drop(all.remove(i)),
            Some(_) => return Ok(all),
            None => all.clear(),
        }
        self.set_bot_setting(actor, chat, "IMAGES", value(all.clone())).await?;
        Ok(all)
    }

    pub async fn search_images(&self, stop: &CancellationToken) {
        let mut changes = self.config.changes();
        let mut last = None;
        loop {
            let now = SEARCH.map(|key| self.config.get(key));
            if last.as_ref() != Some(&now) {
                if now[0] == Some(OptionValue::Bool(true)) {
                    stop.run_until_cancelled(self.search_once()).await;
                }
                last = Some(now);
            }
            if !matches!(stop.run_until_cancelled(changes.changed()).await, Some(Ok(()))) {
                return;
            }
        }
    }

    async fn search_once(&self) {
        let client = match rmlx_net::Client::guarded(Role::User, false) {
            Ok(client) => client,
            Err(error) => return warn!(%error, "IMG_SEARCH: no HTTP client"),
        };
        info!("IMG_SEARCH: fetching images");
        let found = search::find(&*self.config, &client).await;
        let _edit = EDITS.lock().await;
        let mut all = images(&*self.config);
        let (mut seen, before): (HashSet<String>, usize) = (all.iter().cloned().collect(), all.len());
        all.extend(found.into_iter().filter(|url| seen.insert(url.clone())));
        let (added, total) = (all.len() - before, all.len());
        if added == 0 {
            return;
        }
        match self.config.set("IMAGES", value(all)).await {
            Ok(()) => info!(added, total, "IMG_SEARCH: images added"),
            Err(error) => warn!(%error, "IMG_SEARCH: the images weren't saved"),
        }
    }
}
