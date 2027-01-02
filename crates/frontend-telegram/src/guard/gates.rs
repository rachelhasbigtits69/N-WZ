//! Task gate hook: force-sub, `BOT_PM` and verify token, refused as one message; a store error refuses the task.
//! `TelegramGate`: the hook; `load_shorteners`: reads `shortener.txt`; `verify`, `force_sub`, `bot_pm`: the checks;
//! `shorten`, `short`: verify link shortening; `numbered`: several checks as a list.

use std::fmt;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_engine::access::auth::Auth;
use rmlx_engine::access::gates::{GateHook, Refusal};
use rmlx_engine::clock::Clock;
use rmlx_engine::config::i18n::I18n;
use rmlx_engine::config::settings::Config;
use rmlx_engine::core::Core;
use rmlx_net::{Client, Method, Request, Url};
use rmlx_types::{ChatRef, OptionValue, Role, Settings, TaskSpec, UserId};
use tracing::warn;

use crate::client::transport::Transport;
use crate::dispatch::handler::HandlerError;
use crate::guard::tokens::Tokens;
use crate::guard::tokens::payload;
use crate::settings::{seconds_setting, text_setting};
use crate::ui::format::time;
use crate::ui::render::Tr;

const SHORTEN_TRIES: u32 = 4;
const SHORTEN_TIMEOUT: Duration = Duration::from_secs(10);

pub struct TelegramGate {
    auth: Auth,
    transport: Arc<dyn Transport>,
    config: Arc<Config>,
    i18n: Arc<I18n>,
    clock: Arc<dyn Clock>,
    tokens: Arc<Tokens>,
    http: Client,
    shorteners: RwLock<Vec<(String, String)>>,
}

impl fmt::Debug for TelegramGate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelegramGate").finish_non_exhaustive()
    }
}

#[derive(Default)]
struct Checks {
    lines: Vec<String>,
    header: Vec<(String, String)>,
    body: Vec<(String, String)>,
    footer: Vec<(String, String)>,
}

impl TelegramGate {
    #[must_use]
    pub fn new(
        auth: Auth,
        transport: Arc<dyn Transport>,
        config: Arc<Config>,
        i18n: Arc<I18n>,
        clock: Arc<dyn Clock>,
        tokens: Arc<Tokens>,
        http: Client,
    ) -> Self {
        Self { auth, transport, config, i18n, clock, tokens, http, shorteners: RwLock::default() }
    }

    pub async fn load_shorteners(&self, core: &Core) -> Result<usize, HandlerError> {
        let text = match core.bot_file("shortener.txt").await? {
            Some(path) => tokio::fs::read_to_string(path).await?,
            None => String::new(),
        };
        let shorteners: Vec<(String, String)> = text
            .lines()
            .filter_map(|line| match line.split_whitespace().collect::<Vec<_>>()[..] {
                [domain, key] => Some((domain.to_owned(), key.to_owned())),
                _ => None,
            })
            .collect();
        let count = shorteners.len();
        *self.shorteners.write().unwrap_or_else(PoisonError::into_inner) = shorteners;
        Ok(count)
    }

    async fn verify(&self, owner: UserId, telegram: i64, tr: &Tr, checks: &mut Checks) -> Result<(), Refusal> {
        let timeout = seconds_setting(&*self.config, "VERIFY_TIMEOUT");
        if timeout == 0 || self.auth.verified(owner).await.map_err(|e| unavailable(&e))? {
            return Ok(());
        }
        let token =
            self.tokens.issue(owner, Duration::from_secs(timeout), self.clock.now()).map_err(|e| unavailable(&e))?;
        let bot = self.transport.me().await.ok().and_then(|me| me.username).unwrap_or_default();
        let link = self.shorten(&format!("https://t.me/{bot}?start={}", payload(&token, telegram))).await;
        checks.lines.push(tr.get("tg_access.checks.verify", &[("validity", &time(timeout))]));
        checks.body.push((tr.get("tg_access.checks.verify_button", &[]), link));
        Ok(())
    }

    async fn shorten(&self, long: &str) -> String {
        let protected = text_setting(&*self.config, "PROTECTED_API");
        let shorteners = self.shorteners.read().unwrap_or_else(PoisonError::into_inner).clone();
        if protected.is_none() && shorteners.is_empty() {
            return long.to_owned();
        }
        for attempt in 1..=SHORTEN_TRIES {
            if let Some(short) = self.short(long, protected.as_deref(), &shorteners).await {
                return short;
            }
            warn!(attempt, "the link shortener failed");
            if attempt < SHORTEN_TRIES {
                tokio::time::sleep(Duration::from_millis(800)).await;
            }
        }
        long.to_owned()
    }

    async fn short(&self, long: &str, protected: Option<&str>, entries: &[(String, String)]) -> Option<String> {
        let Some(api) = protected else {
            let (domain, key) = entries.get(getrandom::u32().ok()? as usize % entries.len())?;
            let kind = shorteners::api(domain);
            let Some(mut request) = shorteners::request(kind, domain, key, long) else {
                return shorteners::linkvertise(key, long);
            };
            *request.timeout_mut() = Some(SHORTEN_TIMEOUT);
            let body = self.http.execute(request).await.ok()?.bytes().await.ok()?;
            return shorteners::short_link(kind, &body);
        };
        let mut request = Request::new(Method::GET, Url::parse_with_params(api, [("url", long)]).ok()?);
        *request.timeout_mut() = Some(SHORTEN_TIMEOUT);
        let body = self.http.execute(request).await.ok()?.bytes().await.ok()?;
        let answer: serde_json::Value = serde_json::from_slice(&body).ok()?;
        if answer["status"] != "success" {
            return None;
        }
        answer["url"].as_str().filter(|s| !s.is_empty()).map(str::to_owned)
    }

    async fn force_sub(&self, settings: &dyn Settings, telegram: i64, tr: &Tr, checks: &mut Checks) {
        let Some(OptionValue::List(ids)) = settings.get("FORCE_SUB_IDS") else { return };
        let before = checks.footer.len();
        for id in ids {
            let OptionValue::Str(id) = id else { continue };
            let chat = match id.strip_prefix('@') {
                Some(name) => self.transport.resolve_chat(name).await.map_err(|e| e.to_string()),
                None => id
                    .starts_with("-100")
                    .then(|| id.parse::<i64>().ok())
                    .flatten()
                    .ok_or_else(|| "not a -100… id".into()),
            };
            let chat = match chat {
                Ok(chat) => chat,
                Err(error) => {
                    warn!(chat = id, %error, "FORCE_SUB_IDS entry skipped");
                    continue;
                }
            };
            match self.transport.is_member(chat, telegram).await {
                Ok(true) => {}
                Ok(false) => match self.transport.chat(chat).await {
                    Ok(info) => {
                        let link = info.username.map(|u| format!("https://t.me/{u}")).or(info.invite_link);
                        if let Some(link) = link {
                            checks.footer.push((tr.get("tg_access.checks.join", &[("title", &info.title)]), link));
                        }
                    }
                    Err(e) => warn!(chat, error = %e, "force-sub chat"),
                },
                Err(e) => warn!(chat, error = %e, "force-sub membership"),
            }
        }
        if checks.footer.len() > before {
            checks.lines.push(tr.get("tg_access.checks.force_sub", &[]));
        }
    }

    async fn bot_pm(&self, telegram: i64, tr: &Tr, checks: &mut Checks) {
        if self.transport.typing(ChatRef { chat: telegram, thread: None }).await.is_ok() {
            return;
        }
        checks.lines.push(tr.get("tg_access.checks.bot_pm", &[]));
        let bot = self.transport.me().await.ok().and_then(|me| me.username).unwrap_or_default();
        checks.header.push((tr.get("tg_access.checks.start_bot", &[]), format!("https://t.me/{bot}?start=start")));
    }
}

fn numbered(mut lines: Vec<String>) -> String {
    if lines.len() == 1 {
        return lines.remove(0);
    }
    let lines: Vec<String> = lines.iter().enumerate().map(|(i, line)| format!("{}. {line}", i + 1)).collect();
    lines.join("\n")
}

fn unavailable(error: &dyn fmt::Display) -> Refusal {
    warn!(%error, "gate hook");
    Refusal { key: "core.unavailable", args: Vec::new(), links: Vec::new() }
}

#[async_trait]
impl GateHook for TelegramGate {
    async fn check(&self, spec: &TaskSpec, role: Role) -> Result<(), Refusal> {
        if spec.origin.telegram().is_none() {
            return Ok(());
        }
        let Some(telegram) = self.auth.telegram_id(spec.owner).await.map_err(|e| unavailable(&e))? else {
            return Ok(());
        };
        let settings = self.config.user(spec.owner).await.map_err(|e| unavailable(&e))?;
        let tr = Tr::new(Arc::clone(&self.i18n), &settings);
        let mut checks = Checks::default();
        if role < Role::Sudo {
            self.force_sub(&settings, telegram, &tr, &mut checks).await;
        }
        let on = |key| matches!(settings.get(key), Some(OptionValue::Bool(true)));
        let group = spec.origin.telegram().is_some_and(|(chat, _)| chat.chat < 0);
        if on("BOT_PM") || group && on("SAFE_MODE") {
            self.bot_pm(telegram, &tr, &mut checks).await;
        }
        if role < Role::Sudo {
            self.verify(spec.owner, telegram, &tr, &mut checks).await?;
        }
        if checks.lines.is_empty() {
            return Ok(());
        }
        Err(Refusal {
            key: "tg_access.checks.message",
            args: vec![("checks", numbered(checks.lines))],
            links: [checks.header, checks.body, checks.footer].concat(),
        })
    }
}

mod shorteners;

#[cfg(test)]
mod tests;
