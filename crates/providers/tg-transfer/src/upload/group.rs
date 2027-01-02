//! `MEDIA_GROUP`: regroups sent volumes of one name into albums of 10 per kind. `key`: the name volumes share;
//! `Groups`: open groups; `group`: adds a sent volume; `flush`: sends groups when the next file joins none; `regroup`:
//! resends as an album and deletes singles, keeping them on failure.

use std::path::{Path, PathBuf};

use rmlx_types::{ChatRef, Transmission};
use tracing::warn;

use super::send::{Album, Sent, Via, retry};
use super::{Done, Run, State, caption, file_name, folder};

pub(crate) fn key(name: &str) -> Option<&str> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if let Some((stem, number)) = name.rsplit_once('.')
        && !stem.is_empty()
        && digits(number)
    {
        return Some(stem);
    }
    name.rmatch_indices(".part").find_map(|(at, _)| {
        let (number, ext) = name[at + 5..].split_once('.')?;
        (at > 0 && digits(number) && !ext.is_empty()).then(|| &name[..at])
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Member {
    pub(crate) index: usize,
    pub(crate) id: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Group {
    pub(crate) album: Album,
    pub(crate) name: (PathBuf, String),
    pub(crate) via: Via,
    pub(crate) chat: ChatRef,
    pub(crate) reply: Option<i32>,
    pub(crate) members: Vec<Member>,
}

#[derive(Debug, Default)]
pub(crate) struct Groups(Vec<Group>);

impl Groups {
    pub(crate) fn add(&mut self, group: Group) -> Option<Group> {
        let at = match self.0.iter().position(|g| g.album == group.album && g.name == group.name) {
            Some(at) => {
                self.0[at].members.extend(group.members);
                at
            }
            None => {
                self.0.push(group);
                self.0.len() - 1
            }
        };
        (self.0[at].members.len() >= 10).then(|| self.0.remove(at))
    }

    pub(crate) fn joins(&self, folder: &Path, name: &str) -> bool {
        key(name).is_some_and(|key| self.0.iter().any(|g| g.name.0 == folder && g.name.1 == key))
    }

    pub(crate) fn ready(&mut self) -> Vec<Group> {
        let (ready, open) = std::mem::take(&mut self.0).into_iter().partition(|g| g.members.len() > 1);
        self.0 = open;
        ready
    }
}

impl Run<'_> {
    pub(super) async fn group(&self, state: &mut State, done: &Done<'_>, sent: &Sent) {
        let (Some(album), Some(key)) = (sent.album, key(&done.name)) else { return };
        let via = if self.mode == Transmission::User && self.session { Via::User } else { Via::Bot };
        let member = Member { index: state.files.len() - 1, id: sent.id };
        let name = (folder(done.entry), key.to_owned());
        let group = Group { album, name, via, chat: self.chat, reply: done.reply, members: vec![member] };
        if let Some(full) = state.groups.add(group) {
            self.regroup(state, full).await;
        }
    }

    pub(super) async fn flush(&self, state: &mut State, done: &Done<'_>) {
        let next = done.next.map(|n| (folder(n), caption::name(&self.style, &file_name(n))));
        if !next.is_some_and(|(folder, name)| state.groups.joins(&folder, &name)) {
            for group in state.groups.ready() {
                self.regroup(state, group).await;
            }
        }
    }

    pub(super) async fn regroup(&self, state: &mut State, group: Group) {
        let ids: Vec<i32> = group.members.iter().map(|m| m.id).collect();
        let album = match retry(|| self.sender.album(group.via, group.chat, group.reply, &ids)).await {
            Ok(album) => album,
            Err(e) => {
                warn!(%e, "the volumes can't be regrouped; the singles stay");
                return;
            }
        };
        if let Err(e) = retry(|| self.sender.delete(group.via, group.chat.chat, &ids)).await {
            warn!(%e, "the singles of an album can't be deleted");
        }
        for (member, sent) in group.members.iter().zip(&album) {
            if let Some(file) = state.files.get_mut(member.index) {
                file.message = i64::from(sent.id);
                file.link.clone_from(&sent.link);
            }
            if let Some(via) = state.posted.get_mut(member.index) {
                *via = group.via;
            }
        }
        if let Some(last) = album.last() {
            state.last = Some((last.chat, last.id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::key;

    #[test]
    fn volumes_group_under_their_name() {
        assert_eq!(key("a.mkv.001"), Some("a.mkv"));
        assert_eq!(key("a.part12.rar"), Some("a"));
        assert_eq!(key("a.mkv"), None);
        assert_eq!(key(".001"), None);
    }
}
