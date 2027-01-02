//! The session vault's doors on `Core`: sealing, locking and removing a user's session. `lock_session`: wipes the key,
//! running tasks keep theirs; `seal_session`: seals under a passphrase, frontend checks lengths and private chat
//! first; `remove_session`: deletes the session and its key; `end_unlock`: fails tasks waiting on the passphrase;
//! `session_left`: the key's remaining time.

use std::time::Duration;

use rmlx_types::{Actor, ChatRef, UserId};

use super::{Core, CoreError};
use crate::access::gates::Refusal;
use crate::crypto::sealed;
use crate::vault::{Ended, sealed_text};

impl Core {
    pub fn lock_session(&self, actor: &Actor) -> bool {
        self.tasks.vault.purge(actor.user)
    }

    pub async fn seal_session(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        passphrase: &str,
        session: &str,
    ) -> Result<(), CoreError> {
        self.check(actor, &self.ops.set_user_setting, None, chat).await?;
        let failed = || CoreError::Refused(Refusal::new("vault.seal_failed", &[]));
        let aad = self.tasks.vault.aad(actor.user).await.map_err(|_| failed())?;
        let (record, key) = sealed::seal(passphrase, &aad, session).await.map_err(|_| failed())?;
        let text = sealed_text(&record).map_err(|_| failed())?;
        self.store_session(actor.user, Some(text)).await?;
        self.tasks.vault.put(actor.user, key);
        Ok(())
    }

    pub async fn remove_session(&self, actor: &Actor, chat: Option<ChatRef>) -> Result<(), CoreError> {
        self.check(actor, &self.ops.set_user_setting, None, chat).await?;
        self.store_session(actor.user, None).await?;
        self.tasks.vault.purge(actor.user);
        Ok(())
    }

    pub fn end_unlock(&self, actor: &Actor, why: Ended) {
        self.tasks.vault.end(actor.user, why);
    }

    #[must_use]
    pub fn session_left(&self, user: UserId) -> Option<Duration> {
        self.tasks.vault.left(user)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::time::Duration;

    use async_trait::async_trait;
    use rmlx_types::{Answer, AskError, Asker, Progress, Prompt, Secret, Sessions, TaskCtx, TaskId};
    use tokio_util::sync::CancellationToken;

    use crate::core::tests::{OWNER, actor, setup_with};

    const PASSPHRASE: &str = "correct horse battery";
    const SESSION: &str = "1BVtsOK8Bu5-session-string";

    struct Answers(AtomicUsize);

    #[async_trait]
    impl Asker for Answers {
        async fn ask(&self, _: TaskId, prompt: Prompt) -> Result<Answer, AskError> {
            assert!(matches!(prompt, Prompt::Passphrase { .. }));
            self.0.fetch_add(1, SeqCst);
            tokio::task::yield_now().await;
            Ok(Answer::Text(Secret::new(PASSPHRASE)))
        }
    }

    #[tokio::test]
    async fn a_key_is_gone_one_second_after_its_ttl() {
        let s = setup_with("USER_SESSION_KEY_TTL = 60").await;
        s.core.seal_session(&actor(OWNER), None, PASSPHRASE, SESSION).await.unwrap();
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(59)).await;
        assert!(s.core.session_left(OWNER).is_some());
        tokio::time::advance(Duration::from_secs(2)).await;
        tokio::task::yield_now().await;
        assert!(!s.core.lock_session(&actor(OWNER)), "already wiped");
    }

    #[tokio::test]
    async fn two_tasks_needing_the_same_locked_session_ask_once() {
        let s = setup_with("").await;
        s.core.seal_session(&actor(OWNER), None, PASSPHRASE, SESSION).await.unwrap();
        assert!(s.core.lock_session(&actor(OWNER)));
        let answers = Arc::new(Answers(AtomicUsize::new(0)));
        let settings = Arc::new(s.core.config.user(OWNER).await.unwrap());
        let ctx = |id| TaskCtx {
            id: TaskId(id),
            progress: Arc::new(Progress::default()),
            cancel: CancellationToken::new(),
            folder: "downloads".into(),
            settings: Arc::clone(&settings) as _,
            asker: Arc::clone(&answers) as _,
            files: Arc::new(rmlx_types::NoFiles),
            leech: None,
            media: None,
            prober: None,
            sessions: None,
        };
        let (one, two) = (ctx(1), ctx(2));
        let vault = &s.core.tasks.vault;
        let (one, two) = tokio::join!(vault.open(OWNER, &one), vault.open(OWNER, &two));
        for opened in [one, two] {
            assert_eq!(opened.unwrap().unwrap().expose(), SESSION);
        }
        assert_eq!(answers.0.load(SeqCst), 1);
    }
}
