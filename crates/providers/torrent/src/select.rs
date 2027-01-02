//! `-s`: choosing files after metadata and before any data moves. `Wanted`: a non-padding file; `ask`: prompts the
//! user; `select`: applies the choice and size; `files`, `only_files`, `total`: views; `remove_unselected`: deletes
//! parts of unwanted files.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use rmlx_types::{Answer, Prompt, PromptFile, TaskCtx, TaskError};

use crate::session::{Engine, Slot, failed};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub(crate) index: usize,
    pub(crate) path: PathBuf,
    pub(crate) size: u64,
    pub(crate) selected: bool,
}

pub(crate) fn only_files(files: &[Wanted]) -> HashSet<usize> {
    files.iter().filter(|f| f.selected).map(|f| f.index).collect()
}

pub(crate) fn total(files: &[Wanted]) -> u64 {
    files.iter().filter(|f| f.selected).map(|f| f.size).sum()
}

pub(crate) async fn files(slot: &Slot) -> Vec<PromptFile> {
    let state = slot.state.lock().await;
    state.files.iter().map(|f| PromptFile { path: f.path.clone(), size: f.size }).collect()
}

pub(crate) async fn select(engine: &Engine, slot: &Slot, ctx: &TaskCtx, chosen: &[usize]) -> Result<(), TaskError> {
    let mut state = slot.state.lock().await;
    if !chosen.iter().any(|&i| i < state.files.len()) {
        return Err(TaskError::failed("torrent.none_selected", "no file of the torrent was selected"));
    }
    for (i, file) in state.files.iter_mut().enumerate() {
        file.selected = chosen.contains(&i);
    }
    if let Some(torrent) = &state.torrent {
        let session = engine.session().await?;
        session.update_only_files(torrent, &only_files(&state.files)).await.map_err(failed)?;
    }
    let now = state.before + total(&state.files);
    ctx.progress.set_total(now + state.after);
    if state.torrent.is_some() {
        ctx.progress.set_goal(now);
    }
    Ok(())
}

pub(crate) async fn ask(engine: &Engine, slot: &Slot, ctx: &TaskCtx) -> Result<(), TaskError> {
    match ctx.ask(Prompt::SelectFiles(files(slot).await)).await? {
        Answer::Selected(chosen) => select(engine, slot, ctx, &chosen).await,
        other => Err(TaskError::failed("torrent.none_selected", format!("{other:?} selects no file"))),
    }
}

pub(crate) async fn remove_unselected(folder: &Path, files: &[Wanted]) {
    for file in files.iter().filter(|f| !f.selected) {
        if let Err(error) = tokio::fs::remove_file(folder.join(&file.path)).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("removing unselected {}: {error}", file.path.display());
        }
    }
}
