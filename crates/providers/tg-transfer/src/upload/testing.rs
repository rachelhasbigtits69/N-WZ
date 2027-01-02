//! `FakeSender`, a test `Sender` recording every call and bytes read, with configurable refusals and rights; `Map`:
//! settings from pairs.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_telegram::lease::Seat;
use rmlx_types::{BotReads, ChatRef, LeechKind, OptionValue, Settings};
use tokio::io::AsyncReadExt;
use vaegram::types::PeerRef;
use vaegram::{Error, RpcError};

use super::send::{Album, Label, Meter, Outgoing, Sender, Sent, Via};
use rmlx_telegram::room::{Rights, Room, RoomKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Call {
    Send {
        id: i32,
        name: String,
        via: Via,
        chat: ChatRef,
        reply: Option<i32>,
        kind: LeechKind,
        bytes: Vec<u8>,
        seen: BTreeSet<String>,
        buttons: Vec<Label>,
    },
    Photos {
        chat: i64,
        ids: Vec<i32>,
        reply: Option<i32>,
    },
    Album {
        ids: Vec<i32>,
        reply: Option<i32>,
        sent: Vec<i32>,
    },
    Delete {
        ids: Vec<i32>,
    },
    Copy {
        from: i64,
        id: i32,
        to: ChatRef,
        sent: i32,
    },
}

#[derive(Debug, Default)]
pub(super) struct Log {
    calls: Vec<Call>,
    last: i32,
    albums: HashMap<i32, Option<Album>>,
}

impl Log {
    fn next(&mut self, chat: i64, album: Option<Album>) -> Sent {
        self.last += 1;
        self.albums.insert(self.last, album);
        Sent { chat, id: self.last, link: Some(format!("https://t.me/c/1/{}", self.last)), album }
    }
}

pub(crate) type Standing = (Via, i64, Option<i64>);

#[derive(Debug, Default)]
pub(crate) struct FakeSender {
    pub(crate) session: Option<u64>,
    pub(crate) refuse: Vec<(String, RpcError)>,
    pub(crate) watch: Option<PathBuf>,
    pub(crate) seats: Vec<Seat>,
    pub(crate) delays: Vec<(String, Duration)>,
    pub(crate) rights: Vec<(Standing, Rights)>,
    pub(crate) hidden: Vec<(Via, i64)>,
    pub(crate) unstarted: Vec<i64>,
    pub(crate) usernames: Vec<(String, i64)>,
    pub(super) log: Mutex<Log>,
}

impl FakeSender {
    pub(crate) fn calls(&self) -> Vec<Call> {
        self.log().calls.clone()
    }

    fn log(&self) -> std::sync::MutexGuard<'_, Log> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Map(pub(crate) Vec<(&'static str, OptionValue)>);

impl Settings for Map {
    fn get(&self, key: &str) -> Option<OptionValue> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone())
    }
}

fn names(folder: &Path) -> BTreeSet<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries.map(|e| e.file_name().to_string_lossy().into_owned()).collect()
}

#[async_trait]
impl Sender for FakeSender {
    fn session(&self) -> Option<u64> {
        self.session
    }

    async fn send(&self, out: &Outgoing<'_>, meter: &Meter) -> Result<Sent, Error> {
        let mut reader = out.body.open(meter).await?;
        let (mut bytes, mut seen, mut buf) = (Vec::new(), BTreeSet::new(), vec![0; 1 << 20]);
        loop {
            seen.extend(self.watch.as_deref().map(names).unwrap_or_default());
            match reader.read(&mut buf).await? {
                0 => break,
                n => bytes.extend_from_slice(&buf[..n]),
            }
        }
        if let Some((_, delay)) = self.delays.iter().find(|(name, _)| name == out.name) {
            tokio::time::sleep(*delay).await;
        }
        if let Some((_, error)) = self.refuse.iter().find(|(name, _)| name == out.name) {
            return Err(Error::Rpc(error.clone()));
        }
        let album = match out.media.kind {
            LeechKind::Video => Some(Album::Videos),
            LeechKind::Document => Some(Album::Documents),
            LeechKind::Audio | LeechKind::Photo => None,
        };
        let mut log = self.log();
        let sent = log.next(out.chat.chat, album);
        let (name, via, chat, reply, kind) = (out.name.to_owned(), out.via, out.chat, out.reply, out.media.kind);
        log.calls.push(Call::Send {
            id: sent.id,
            name,
            via,
            chat,
            reply,
            kind,
            bytes,
            seen,
            buttons: out.buttons.to_vec(),
        });
        Ok(sent)
    }

    async fn photos(&self, chat: ChatRef, reply: Option<i32>, photos: &[PathBuf]) -> Result<Vec<Sent>, Error> {
        let mut log = self.log();
        let sent: Vec<Sent> = photos.iter().map(|_| log.next(chat.chat, None)).collect();
        log.calls.push(Call::Photos { chat: chat.chat, ids: sent.iter().map(|s| s.id).collect(), reply });
        Ok(sent)
    }

    async fn album(&self, _: Via, chat: ChatRef, reply: Option<i32>, ids: &[i32]) -> Result<Vec<Sent>, Error> {
        let mut log = self.log();
        let kinds: Vec<Option<Album>> = ids.iter().filter_map(|id| log.albums.get(id).copied()).collect();
        if kinds.len() != ids.len() || !(2..=10).contains(&ids.len()) {
            return Err(Error::Unexpected("not an album"));
        }
        let sent: Vec<Sent> = kinds.into_iter().map(|album| log.next(chat.chat, album)).collect();
        log.calls.push(Call::Album { ids: ids.to_vec(), reply, sent: sent.iter().map(|s| s.id).collect() });
        Ok(sent)
    }

    async fn delete(&self, _: Via, _: i64, ids: &[i32]) -> Result<(), Error> {
        let mut log = self.log();
        for id in ids {
            log.albums.remove(id);
        }
        log.calls.push(Call::Delete { ids: ids.to_vec() });
        Ok(())
    }

    async fn save_image(&self, _: (PeerRef, BotReads), _: i32, _: u64, _: &Path) -> Result<bool, Error> {
        Ok(false)
    }

    fn seats(&self) -> Vec<Seat> {
        self.seats.clone()
    }

    async fn room(&self, via: Via, chat: &PeerRef) -> Result<Room, Error> {
        let id = match chat {
            PeerRef::Id(id) => Some(*id),
            PeerRef::Username(name) => self.usernames.iter().find(|(n, _)| **n == **name).map(|(_, id)| *id),
            _ => None,
        };
        let not_found = || Error::Rpc(RpcError::new(400, "CHANNEL_INVALID", None));
        let id = id.filter(|id| !self.hidden.contains(&(via, *id))).ok_or_else(not_found)?;
        Ok(Room { id, kind: if id > 0 { RoomKind::Private } else { RoomKind::Group }, open: true })
    }

    async fn rights(&self, via: Via, room: Room, who: Option<i64>) -> Result<Rights, Error> {
        let listed = self.rights.iter().find(|(key, _)| *key == (via, room.id, who)).map(|(_, r)| *r);
        Ok(listed.unwrap_or(if who.is_none() { Rights { post: true, manage: true } } else { Rights::default() }))
    }

    async fn typing(&self, chat: i64) -> Result<(), Error> {
        if self.unstarted.contains(&chat) {
            Err(Error::Rpc(RpcError::new(400, "PEER_ID_INVALID", None)))
        } else {
            Ok(())
        }
    }

    async fn copy(&self, from: i64, id: i32, to: ChatRef) -> Result<Sent, Error> {
        let mut log = self.log();
        let sent = log.next(to.chat, None);
        log.calls.push(Call::Copy { from, id, to, sent: sent.id });
        Ok(sent)
    }
}
