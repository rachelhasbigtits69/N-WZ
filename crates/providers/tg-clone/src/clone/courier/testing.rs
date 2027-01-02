//! `FakeCourier`, a test `Courier`. `with`: its source messages; `calls`: every call made; `Op`: which call a scripted
//! refusal fails.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use rmlx_types::{BotReads, ChatRef};
use vaegram::types::PeerRef;
use vaegram::{Error, RpcError};

use super::{Courier, Sent};
use crate::clone::message::Msg;
use rmlx_telegram::room::{Room, RoomKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Messages,
    Group,
    Copy,
    CopyGroup,
    Forward,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Call {
    Messages { ids: Vec<i32> },
    Group { id: i32 },
    Copy { to: i64, from: i64, id: i32 },
    CopyGroup { to: i64, from: i64, first: i32 },
    Forward { to: i64, from: i64, ids: Vec<i32> },
}

#[derive(Debug, Default)]
pub(crate) struct Log {
    calls: Vec<Call>,
    last: i32,
}

#[derive(Debug, Default)]
pub(crate) struct FakeCourier {
    pub(crate) source: BTreeMap<i32, Msg>,
    pub(crate) refuse: Vec<(Op, RpcError)>,
    pub(crate) posters: Vec<(i64, i64)>,
    pub(crate) names: Vec<(String, i64)>,
    pub(crate) flood_once: Mutex<Vec<i32>>,
    pub(crate) log: Mutex<Log>,
}

impl FakeCourier {
    pub(crate) fn with(msgs: Vec<Msg>) -> Self {
        Self { source: msgs.into_iter().map(|m| (m.id, m)).collect(), ..Self::default() }
    }

    pub(crate) fn calls(&self) -> Vec<Call> {
        self.log().calls.clone()
    }

    fn log(&self) -> std::sync::MutexGuard<'_, Log> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn refused(&self, op: Op) -> Option<Error> {
        self.refuse.iter().find(|(o, _)| *o == op).map(|(_, e)| Error::Rpc(e.clone()))
    }

    fn send(&self, to: i64) -> Sent {
        let mut log = self.log();
        log.last += 1;
        Sent { chat: to, id: log.last, link: Some(format!("https://t.me/c/{to}/{}", log.last)) }
    }
}

#[async_trait]
impl Courier for FakeCourier {
    async fn messages(&self, _: &PeerRef, ids: &[i32]) -> Result<Vec<Option<Msg>>, Error> {
        let mut log = self.log();
        log.calls.push(Call::Messages { ids: ids.to_vec() });
        drop(log);
        if let Some(error) = self.refused(Op::Messages) {
            return Err(error);
        }
        Ok(ids.iter().map(|id| self.source.get(id).cloned()).collect())
    }

    async fn group(&self, _: &PeerRef, id: i32) -> Result<Vec<Msg>, Error> {
        let mut log = self.log();
        log.calls.push(Call::Group { id });
        drop(log);
        if let Some(error) = self.refused(Op::Group) {
            return Err(error);
        }
        let group = self.source.get(&id).and_then(|m| m.group).ok_or_else(|| Error::Unexpected("no such message"))?;
        Ok(self.source.values().filter(|m| m.group == Some(group)).cloned().collect())
    }

    async fn copy(&self, to: ChatRef, from: i64, id: i32) -> Result<Sent, Error> {
        let mut log = self.log();
        log.calls.push(Call::Copy { to: to.chat, from, id });
        drop(log);
        if let Some(error) = self.refused(Op::Copy) {
            return Err(error);
        }
        let mut flooding = self.flood_once.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = flooding.iter().position(|f| *f == id) {
            flooding.remove(at);
            return Err(Error::Rpc(RpcError::new(420, "FLOOD_WAIT", Some(1))));
        }
        drop(flooding);
        Ok(self.send(to.chat))
    }

    async fn copy_group(&self, to: ChatRef, from: i64, first: i32) -> Result<Sent, Error> {
        let mut log = self.log();
        log.calls.push(Call::CopyGroup { to: to.chat, from, first });
        drop(log);
        if let Some(error) = self.refused(Op::CopyGroup) {
            return Err(error);
        }
        Ok(self.send(to.chat))
    }

    async fn forward(&self, to: ChatRef, from: i64, ids: &[i32]) -> Result<Vec<Sent>, Error> {
        let mut log = self.log();
        log.calls.push(Call::Forward { to: to.chat, from, ids: ids.to_vec() });
        drop(log);
        if let Some(error) = self.refused(Op::Forward) {
            return Err(error);
        }
        Ok(ids.iter().map(|_| self.send(to.chat)).collect())
    }

    async fn room(&self, chat: &PeerRef) -> Result<Room, Error> {
        let id = match chat {
            PeerRef::Id(id) => *id,
            PeerRef::Username(name) => {
                let found = self.names.iter().find(|(n, _)| n.as_str() == &**name);
                found.map(|(_, id)| *id).ok_or(Error::Unexpected("no such chat"))?
            }
            _ => return Err(Error::Unexpected("no such chat")),
        };
        Ok(Room { id, kind: RoomKind::Group, open: true })
    }

    async fn may_post(&self, room: Room, who: i64) -> Result<bool, Error> {
        Ok(self.posters.contains(&(room.id, who)))
    }

    async fn may_read(&self, _: &PeerRef, bot: BotReads) -> bool {
        bot == BotReads::Any
    }
}
