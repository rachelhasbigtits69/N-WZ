//! The audit log through the door. `Core::audit`: actions only frontends see; `login_failed`: unproven logins;
//! `audit_log`: `/audit`, owner only; `check`, `refused`: record refusals for a higher role, never strangers or
//! blacklisted; `granted`: role changes; `trim_audit`: drops old entries.

use std::time::Duration;

use rmlx_store::AuditEntry;
use rmlx_types::{Actor, ChatRef, OpSpec, OptionValue, Role, Settings, Surface, UserId};
use tracing::warn;

use super::{Core, CoreError, FrontendOp};
use crate::access::auth::AuthError;
use crate::config::settings::ConfigError;

pub(super) const TRIM: Duration = Duration::from_secs(86_400);

impl Core {
    pub async fn audit(&self, actor: &Actor, action: &str, target: &str, result: &str) {
        self.audit.record(actor, action, target, result).await;
    }

    pub async fn login_failed(&self, how: &str, from: &str) {
        self.audit.stranger(Surface::Web, "web_login", &format!("{how} {from}"), "failed").await;
    }

    pub async fn audit_log(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        count: usize,
    ) -> Result<Vec<AuditEntry>, CoreError> {
        self.allow(actor, chat, FrontendOp::Audit).await?;
        Ok(self.audit.newest(count).await.map_err(ConfigError::from)?)
    }

    pub(super) async fn check(
        &self,
        actor: &Actor,
        op: &OpSpec,
        target: Option<UserId>,
        chat: Option<ChatRef>,
    ) -> Result<Role, CoreError> {
        let checked = self.auth.check(actor, op, target, chat).await.map_err(CoreError::from);
        self.refused(actor, &op.name, target, checked).await
    }

    pub(super) async fn refused<T>(
        &self,
        actor: &Actor,
        action: &str,
        target: Option<UserId>,
        checked: Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        if let Err(CoreError::Auth(AuthError::Needs(_) | AuthError::Protected)) = &checked {
            let target = target.map(|t| t.0.to_string()).unwrap_or_default();
            self.audit.record(actor, action, &target, "refused").await;
        }
        checked
    }

    pub(super) async fn granted(&self, actor: &Actor, op: &OpSpec, target: &str) {
        self.audit.record(actor, &op.name, target, "ok").await;
    }

    pub(super) async fn trim_audit(&self) {
        let Some(OptionValue::Int(days)) = self.config.get("AUDIT_KEEP_DAYS") else { return };
        if let Err(error) = self.audit.trim(Duration::from_secs(days.unsigned_abs().saturating_mul(86_400))).await {
            warn!(%error, "the audit log wasn't trimmed");
        }
    }
}

#[cfg(test)]
mod tests {
    use rmlx_store::AuditEntry;
    use rmlx_types::OptionValue;

    use crate::core::tests::{OTHER, OWNER, SUDO, USER, actor, setup, spec};

    #[tokio::test]
    async fn refusals_grants_and_setting_changes_are_recorded_without_values() {
        let s = setup().await;
        assert!(s.core.users(&actor(USER), None).await.is_err());
        assert!(s.core.submit(&actor(USER), None, spec(OTHER)).await.is_err());
        s.core.blacklist(&actor(SUDO), None, OTHER, None).await.unwrap();
        let hash = Some(OptionValue::Str("0123456789abcdef-secret".into()));
        s.core.set_bot_setting(&actor(OWNER), None, "TELEGRAM_HASH", hash).await.unwrap();

        let log = s.store.load_all::<AuditEntry>().await.unwrap();
        let shown: Vec<_> = log.iter().map(|e| (e.actor, e.action.as_str(), e.result.as_str())).collect();
        let expected = [
            (USER, "list_users", "refused"),
            (USER, "submit", "refused"),
            (SUDO, "blacklist", "ok"),
            (OWNER, "set_bot_setting", "ok"),
        ];
        assert_eq!(shown, expected);
        assert!(!serde_json::to_string(&log).unwrap().contains("secret"));
    }
}
