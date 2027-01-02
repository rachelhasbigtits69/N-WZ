//! The source range as messages and copy units. `span`: chat and ids a `Source` names; `Units`: yields albums whole
//! and other messages alone, filtered; `next`, `fetch`: chunked reads; `confirm`: an album at a range edge stays whole
//! only if the chat's album matches, else singles; `group_runs`: groups by album id.

use std::collections::VecDeque;

use vaegram::Error;
use vaegram::types::PeerRef;

use super::courier::Courier;
use super::filter::Filter;
use super::message::Msg;
use rmlx_types::{Source, TaskError};

const CHUNK: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Span {
    pub chat: PeerRef,
    pub ids: Vec<i32>,
    pub username: Option<String>,
}

pub(crate) fn span(source: &Source) -> Result<Span, TaskError> {
    let bad = || TaskError::failed("tg_clone.bad_link", "the message id is out of range");
    let (chat, message, last, username) = match source {
        Source::TgMessage { chat, message, last } => (PeerRef::Id(chat.chat), *message, *last, None),
        Source::TgPublic { username, message, last } => {
            (PeerRef::Username(username.as_str().into()), *message, *last, Some(username.clone()))
        }
        _ => return Err(TaskError::failed("tg_clone.bad_link", "not a telegram source")),
    };
    let first = i32::try_from(message).map_err(|_| bad())?;
    let last = i32::try_from(last.unwrap_or(message)).map_err(|_| bad())?;
    Ok(Span { chat, ids: ids(first, last), username })
}

pub(crate) fn ids(first: i32, last: i32) -> Vec<i32> {
    (first..=last).collect()
}

pub(crate) struct Units<'a> {
    courier: &'a dyn Courier,
    chat: PeerRef,
    ids: Vec<i32>,
    at: usize,
    filter: &'a Filter,
    carry: Vec<Msg>,
    runs: VecDeque<(Vec<Msg>, bool)>,
    out: VecDeque<Vec<Msg>>,
    first_done: bool,
    finished: bool,
    pub fetched: u32,
    pub dropped: u32,
}

impl<'a> Units<'a> {
    pub(crate) fn new(courier: &'a dyn Courier, chat: PeerRef, ids: Vec<i32>, filter: &'a Filter) -> Self {
        Self {
            courier,
            chat,
            ids,
            at: 0,
            filter,
            carry: Vec::new(),
            runs: VecDeque::new(),
            out: VecDeque::new(),
            first_done: false,
            finished: false,
            fetched: 0,
            dropped: 0,
        }
    }

    pub(crate) async fn next(&mut self) -> Result<Option<Vec<Msg>>, Error> {
        loop {
            if let Some(unit) = self.out.pop_front() {
                return Ok(Some(unit));
            }
            let Some((run, last)) = self.runs.pop_front() else {
                if self.finished {
                    return Ok(None);
                }
                self.fetch().await?;
                continue;
            };
            let edge = last || !self.first_done;
            self.first_done = true;
            for unit in self.confirm(run, edge).await? {
                let passed: Vec<Msg> = unit.iter().filter(|m| self.filter.keep(m)).cloned().collect();
                match passed.len() {
                    0 => self.dropped += unit.len() as u32,
                    n if n == unit.len() => self.out.push_back(unit),
                    _ => {
                        self.dropped += (unit.len() - passed.len()) as u32;
                        self.out.extend(passed.into_iter().map(|m| vec![m]));
                    }
                }
            }
        }
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        if self.at >= self.ids.len() {
            if !self.carry.is_empty() {
                self.runs.push_back((std::mem::take(&mut self.carry), true));
            }
            self.finished = true;
            return Ok(());
        }
        let end = (self.at + CHUNK).min(self.ids.len());
        let want = self.ids[self.at..end].to_vec();
        self.at = end;
        let mut alive: Vec<Msg> = self.courier.messages(&self.chat, &want).await?.into_iter().flatten().collect();
        self.fetched += alive.len() as u32;
        alive.sort_by_key(|m| m.id);
        let mut runs = group_runs(std::mem::take(&mut self.carry).into_iter().chain(alive));
        if runs.last().is_some_and(|run| run[0].group.is_some()) {
            self.carry = runs.pop().unwrap_or_default();
        }
        let last_chunk = self.at == self.ids.len();
        let held = !self.carry.is_empty();
        let n = runs.len();
        for (at, run) in runs.into_iter().enumerate() {
            let last = last_chunk && !held && at + 1 == n;
            self.runs.push_back((run, last));
        }
        if last_chunk && held {
            self.runs.push_back((std::mem::take(&mut self.carry), true));
        }
        Ok(())
    }

    async fn confirm(&self, run: Vec<Msg>, edge: bool) -> Result<Vec<Vec<Msg>>, Error> {
        if !edge || run.len() < 2 {
            return Ok(vec![run]);
        }
        let whole = self.courier.group(&self.chat, run[0].id).await;
        match whole {
            Ok(whole) if whole.len() == run.len() => Ok(vec![run]),
            _ => Ok(run.into_iter().map(|m| vec![m]).collect()),
        }
    }
}

fn group_runs(msgs: impl IntoIterator<Item = Msg>) -> Vec<Vec<Msg>> {
    let mut runs: Vec<Vec<Msg>> = Vec::new();
    for m in msgs {
        let joins =
            m.group.is_some_and(|g| runs.last().is_some_and(|run| run.last().is_some_and(|m| m.group == Some(g))));
        if joins && let Some(run) = runs.last_mut() {
            run.push(m);
            continue;
        }
        runs.push(vec![m]);
    }
    runs
}
