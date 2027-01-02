//! One passphrase prompt per user at a time; every waiting task gets its outcome. `Unlocks::join`, `end`: share or
//! stop a running unlock; `Unlock::run`: asks and opens; `reseal`: upgrades old parameters, outside the core's records
//! lock, so a simultaneous settings edit can be lost.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::FutureExt;
use futures_util::future::{BoxFuture, Shared};
use rmlx_store::{Store, User};
use rmlx_types::{Answer, AskError, OptionValue, Prompt, Secret, TaskCtx, TaskError, UserId};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use tracing::warn;

use super::keys::Keys;
use super::{SESSION, sealed_text};
use crate::crypto::sealed::{self, Key, Record, SealError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Unreachable,
}

type Pending = Shared<BoxFuture<'static, Result<Secret, TaskError>>>;
type Running = HashMap<UserId, (Pending, Option<oneshot::Sender<Ended>>)>;

#[derive(Default)]
pub(super) struct Unlocks(Mutex<Running>);

impl Unlocks {
    fn lock(&self) -> MutexGuard<'_, Running> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) async fn join(
        &self,
        user: UserId,
        cancel: &CancellationToken,
        start: impl FnOnce(oneshot::Receiver<Ended>) -> BoxFuture<'static, Result<Secret, TaskError>>,
    ) -> (Result<Secret, TaskError>, bool) {
        let (pending, mine) = {
            let mut unlocks = self.lock();
            match unlocks.get(&user) {
                Some((pending, _)) => (pending.clone(), false),
                None => {
                    let (tx, rx) = oneshot::channel();
                    let pending = start(rx).shared();
                    unlocks.insert(user, (pending.clone(), Some(tx)));
                    (pending, true)
                }
            }
        };
        let done = cancel.run_until_cancelled(pending.clone()).await;
        if done.is_some() || mine {
            let mut unlocks = self.lock();
            if unlocks.get(&user).is_some_and(|(p, _)| p.ptr_eq(&pending)) {
                unlocks.remove(&user);
            }
        }
        (done.unwrap_or(Err(TaskError::Cancelled)), mine)
    }

    pub(super) fn end(&self, user: UserId, why: Ended) {
        if let Some(tx) = self.lock().get_mut(&user).and_then(|(_, tx)| tx.take()) {
            tx.send(why).ok();
        }
    }
}

fn failed(key: &str) -> TaskError {
    TaskError::failed(key, key)
}

pub(super) struct Unlock {
    pub(super) ctx: TaskCtx,
    pub(super) user: UserId,
    pub(super) text: String,
    pub(super) record: Record,
    pub(super) aad: Vec<u8>,
    pub(super) keys: Keys,
    pub(super) ttl: Duration,
    pub(super) store: Arc<dyn Store>,
}

impl Unlock {
    pub(super) async fn run(self, ended: oneshot::Receiver<Ended>) -> Result<Secret, TaskError> {
        let ended = async {
            match ended.await {
                Ok(why) => why,
                Err(_) => std::future::pending().await,
            }
        };
        let answer = tokio::select! {
            biased;
            answer = self.ctx.ask(Prompt::Passphrase { key: "vault.unlock".into() }) => answer,
            Ended::Unreachable = ended => return Err(failed("vault.unreachable")),
        };
        let passphrase = match answer {
            Ok(Answer::Text(passphrase)) => passphrase,
            Ok(_) => return Err(failed("vault.cancelled")),
            Err(AskError::Timeout) => return Err(failed("vault.timed_out")),
            Err(AskError::Cancelled) => return Err(TaskError::Cancelled),
        };
        let (session, key) = sealed::open(passphrase.expose(), &self.aad, &self.record).await.map_err(|e| match e {
            SealError::Empty => failed("vault.cancelled"),
            e => TaskError::failed("vault.modified", e.to_string()),
        })?;
        let key = if sealed::needs_reseal(&self.record) {
            self.reseal(&passphrase, &session).await.unwrap_or_else(|error| {
                warn!(%error, "the session wasn't sealed again");
                key
            })
        } else {
            key
        };
        self.keys.put(self.user, key, self.ttl);
        Ok(session)
    }

    async fn reseal(&self, passphrase: &Secret, session: &Secret) -> Result<Key, String> {
        let (fresh, key) =
            sealed::seal(passphrase.expose(), &self.aad, session.expose()).await.map_err(|e| e.to_string())?;
        let fresh = sealed_text(&fresh).map_err(|e| e.to_string())?;
        let mut user = self.store.load::<User>(self.user.0).await.map_err(|e| e.to_string())?.ok_or("no user")?;
        if user.settings.get(SESSION) != Some(&OptionValue::Str(self.text.clone())) {
            return Err("the session changed meanwhile".into());
        }
        user.settings.insert(SESSION.into(), OptionValue::Str(fresh));
        self.store.save(&user).await.map_err(|e| e.to_string())?;
        Ok(key)
    }
}
