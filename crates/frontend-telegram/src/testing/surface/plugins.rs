//! Permission test of every `plugins:` button as every caller against a recording plugin host.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_engine::access::auth::AuthError;
use rmlx_engine::core::CoreError;
use rmlx_types::{
    ApprovalCard, IndexEntry, InstallFrom, InstalledPlugin, Marketplace, PermissionAsk, PluginError, PluginSetting,
    PluginState, Plugins, Role,
};

use super::{CALLERS, Caller, GROUP, TAG, outcome, together};
use crate::client::transport::{Callback, Incoming, MessageRef, Sent};
use crate::dispatch::callback::Menu;
use crate::dispatch::router::Router;
use crate::testing::{Harness, OWNER, user};
use crate::ui::render;

const BUTTONS: &[(&str, Role, &str)] = &[
    ("main", Role::Sudo, "list"),
    ("list", Role::Sudo, "list"),
    ("view:echo", Role::Sudo, "list"),
    ("mkt", Role::Sudo, "marketplace"),
    ("show:echo", Role::Sudo, "marketplace"),
    ("install", Role::Sudo, ""),
    ("card:echo", Role::Owner, "card"),
    ("rmask:echo", Role::Sudo, ""),
    ("cfg:echo", Role::Owner, "settings"),
    ("close", Role::Sudo, ""),
    ("stop", Role::Sudo, ""),
    ("upload", Role::Sudo, ""),
    ("github", Role::Sudo, ""),
    ("url", Role::Sudo, ""),
    ("get", Role::Sudo, "install"),
    ("pick", Role::Sudo, ""),
    ("dup", Role::Sudo, ""),
    ("refresh", Role::Sudo, "marketplace"),
    ("on:echo", Role::Owner, "enable"),
    ("off:echo", Role::Owner, "disable"),
    ("approve:echo", Role::Owner, "approve"),
    ("rm:echo", Role::Owner, "uninstall"),
    ("update:echo", Role::Owner, "update"),
    ("cfge:echo:limit", Role::Owner, "settings"),
    ("cfgr:echo", Role::Owner, "settings"),
];

#[derive(Debug)]
struct Record(Arc<Mutex<Vec<String>>>);

impl Record {
    fn noted(&self, method: &str) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(method.to_owned());
    }
}

fn echo() -> InstalledPlugin {
    InstalledPlugin {
        name: "echo".into(),
        version: "1.0.0".into(),
        kind: "command".into(),
        description: "Says it back.".into(),
        author: "rmlx".into(),
        source: "SilentDemonSD/rmlx-plugins@echo-v1.0.0".into(),
        state: PluginState::Disabled,
        commands: vec!["echo".into()],
    }
}

fn market() -> Marketplace {
    Marketplace {
        entries: vec![IndexEntry {
            id: "echo".into(),
            name: "Echo".into(),
            version: "1.0.0".into(),
            author: "rmlx".into(),
            description: "Says it back.".into(),
            icon: String::new(),
            tags: vec!["fun".into()],
            index: "official".into(),
            installed: true,
        }],
        problems: Vec::new(),
    }
}

fn card() -> ApprovalCard {
    ApprovalCard {
        name: "echo".into(),
        version: "1.0.0".into(),
        description: "Says it back.".into(),
        author: "rmlx".into(),
        asks: vec![PermissionAsk {
            permission: "fs:plugin-data".into(),
            words: "keep files in its own data folder".into(),
            granted: true,
        }],
    }
}

#[async_trait]
impl Plugins for Record {
    async fn list(&self) -> Vec<InstalledPlugin> {
        self.noted("list");
        vec![echo()]
    }

    async fn marketplace(&self, _: bool) -> Result<Marketplace, PluginError> {
        self.noted("marketplace");
        Ok(market())
    }

    async fn install(&self, _: InstallFrom, _: Option<String>) -> Result<ApprovalCard, PluginError> {
        self.noted("install");
        Ok(card())
    }

    async fn card(&self, _: &str) -> Result<ApprovalCard, PluginError> {
        self.noted("card");
        Ok(card())
    }

    async fn approve(&self, _: &str) -> Result<(), PluginError> {
        self.noted("approve");
        Ok(())
    }

    async fn enable(&self, _: &str) -> Result<(), PluginError> {
        self.noted("enable");
        Ok(())
    }

    async fn disable(&self, _: &str) -> Result<(), PluginError> {
        self.noted("disable");
        Ok(())
    }

    async fn update(&self, _: &str) -> Result<ApprovalCard, PluginError> {
        self.noted("update");
        Ok(card())
    }

    async fn uninstall(&self, _: &str) -> Result<(), PluginError> {
        self.noted("uninstall");
        Ok(())
    }

    async fn settings(&self, _: &str) -> Result<Vec<PluginSetting>, PluginError> {
        self.noted("settings");
        Ok(vec![PluginSetting {
            key: "limit".into(),
            kind: "int".into(),
            description: "How many times to answer.".into(),
            value: None,
            default: Some("10".into()),
            secret: false,
            min: None,
            max: None,
            choices: Vec::new(),
        }])
    }

    async fn set_setting(&self, _: &str, _: &str, _: Option<String>) -> Result<(), PluginError> {
        self.noted("set_setting");
        Ok(())
    }
}

const ADMIN: [&str; 8] = ["card", "approve", "enable", "disable", "update", "uninstall", "settings", "set_setting"];

async fn verdict(
    h: &Harness,
    caller: Caller,
    id: i64,
    least: Role,
    proves: &str,
    got: &(Vec<Sent>, BTreeSet<String>),
    log: &[String],
) -> Option<String> {
    let (sent, created) = got;
    let tr = h.ctx.tr(h.actor(OWNER).await.user).await;
    let door = |e: AuthError| render::error(&tr, &CoreError::Auth(e)).text();
    let shown: Vec<String> = sent
        .iter()
        .filter_map(|s| match s {
            Sent::Send { rendered, .. } | Sent::Edit { rendered, .. } | Sent::Answer { rendered, .. } => {
                Some(rendered.text())
            }
            _ => None,
        })
        .collect();
    let allowed = match caller {
        Caller::Owner => true,
        Caller::Sudo => least == Role::Sudo,
        _ => false,
    };
    if allowed {
        let refused =
            [AuthError::NoRole, AuthError::Blacklisted, AuthError::Needs(Role::Sudo), AuthError::Needs(Role::Owner)]
                .map(&door);
        let wrong: Vec<&String> = shown.iter().filter(|t| refused.contains(t)).collect();
        let proved = proves.is_empty() || log.iter().any(|m| m == proves);
        return (!proved)
            .then(|| format!("the seam log is {log:?}"))
            .or((!wrong.is_empty()).then(|| format!("refused at the door: {wrong:?}")));
    }
    let expected = || match caller {
        Caller::Sudo => AuthError::Needs(Role::Owner),
        Caller::User => AuthError::Needs(Role::Sudo),
        Caller::Blacklisted(_) => AuthError::Blacklisted,
        _ => AuthError::NoRole,
    };
    let ran: Vec<&String> =
        log.iter().filter(|m| !matches!(caller, Caller::Sudo) || ADMIN.contains(&m.as_str())).collect();
    let contact: BTreeSet<String> =
        matches!(caller, Caller::Roleless).then(|| format!("telegram:{id}")).into_iter().collect();
    let said = door(expected());
    let refused = shown.iter().any(|t| t.contains(&said));
    (!refused || !ran.is_empty() || created != &contact || !h.ctx.multi.lock().unwrap().contains_key(TAG))
        .then(|| format!("expected {:?}, the seam ran {ran:?}, shown {shown:?}, created {created:?}", expected()))
}

async fn mismatches(buttons: &[(&str, Role, &str)]) -> Vec<String> {
    let all = buttons.iter().flat_map(|button| CALLERS.map(|caller| (button, caller)));
    let all = all.filter(|(_, caller)| !matches!(caller, Caller::Anonymous));
    let run = all.map(async |(&(data, least, proves), caller)| {
        let log = Arc::new(Mutex::new(Vec::new()));
        let h = Harness::with_plugins("", Arc::new(Record(Arc::clone(&log)))).await;
        let id = caller.enter(&h).await.unwrap();
        h.ctx.multi.lock().unwrap().insert(TAG.to_owned(), rmlx_types::UserId(0));
        let at = MessageRef { chat: GROUP, id: 50 };
        let expires = h.ctx.clock.now() + Duration::from_secs(60);
        h.ctx.menus.open(GROUP.chat, at.id, Menu { area: "plugins", owner: None, expires });
        let press =
            Incoming::Callback(Callback { id: 9, from: user(id), message: at, data: format!("plugins:{data}") });
        let got = outcome(&h, &Router::new(), press).await;
        let log = log.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let wrong = verdict(&h, caller, id, least, proves, &got, &log).await;
        wrong.map(|e| format!("plugins:{data} as {caller:?}: {e}"))
    });
    together(run).await
}

#[tokio::test]
async fn every_plugins_button_as_every_caller_matches_the_table() {
    let wrong = mismatches(BUTTONS).await;
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test]
async fn making_a_plugin_admin_action_sudos_fails_the_table() {
    let wrong = mismatches(&[("approve:echo", Role::Sudo, "approve")]).await;
    assert_eq!(wrong.len(), 1, "{}", wrong.join("\n"));
    assert!(wrong[0].starts_with("plugins:approve:echo as Sudo"), "{wrong:?}");
}
