//! `/exportsession`: logs an account in by PM conversation and sends its session string to its Saved Messages.
//! `Login`: the login steps, implemented by `VaeGram` in memory only; `Flow`: the conversation, deleting each typed
//! input: `screen`: the card with what is known so far, `prompt`: a question and its time limit, `stopped`: the end;
//! `export_session`, `run`, `log_in`: drive it; `export_press`: cancels.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::{OptionValue, Settings, UserId};
use thiserror::Error;
use tokio::time::Instant;
use tracing::warn;

use crate::client::transport::MessageRef;
use crate::dispatch::callback::Menu;
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::ui::menu::button;
use crate::ui::render::{ButtonStyle, Rendered, Tr};

const WAIT: Duration = Duration::from_secs(120);

#[derive(Debug, Error)]
pub enum LoginError {
    #[error("flood wait of {0:?}")]
    Flood(Duration),
    #[error("API_ID_INVALID")]
    ApiId,
    #[error("PHONE_NUMBER_INVALID")]
    Phone,
    #[error("PHONE_CODE_INVALID")]
    CodeInvalid,
    #[error("PHONE_CODE_EXPIRED")]
    CodeExpired,
    #[error("PASSWORD_HASH_INVALID")]
    WrongPassword,
    #[error("SESSION_PASSWORD_NEEDED")]
    Password { hint: Option<String> },
    #[error("{0}")]
    Other(String),
}

#[async_trait]
pub trait Login: Send {
    async fn send_code(&mut self, phone: &str) -> Result<(), LoginError>;
    async fn sign_in(&mut self, code: &str) -> Result<(), LoginError>;
    async fn check_password(&mut self, password: &str) -> Result<(), LoginError>;
    fn export(&self) -> Result<String, LoginError>;
    async fn send_saved(&mut self, text: &Rendered) -> Result<(), LoginError>;
    async fn close(&mut self);
}

#[derive(Debug)]
struct VaeGram {
    api_id: i32,
    api_hash: String,
    client: Option<vaegram::Client>,
    phone: String,
    code_hash: String,
}

impl VaeGram {
    fn client(&self) -> Result<&vaegram::Client, LoginError> {
        self.client.as_ref().ok_or_else(|| LoginError::Other("not connected".into()))
    }
}

fn login_error(e: vaegram::Error) -> LoginError {
    let vaegram::Error::Rpc(rpc) = &e else { return LoginError::Other(e.to_string()) };
    if let Some(wait) = rpc.flood_wait() {
        return LoginError::Flood(wait);
    }
    match rpc.name.as_str() {
        "API_ID_INVALID" => LoginError::ApiId,
        "PHONE_NUMBER_INVALID" => LoginError::Phone,
        "PHONE_CODE_INVALID" => LoginError::CodeInvalid,
        "PHONE_CODE_EXPIRED" => LoginError::CodeExpired,
        "PASSWORD_HASH_INVALID" => LoginError::WrongPassword,
        "SESSION_PASSWORD_NEEDED" => LoginError::Password { hint: None },
        _ => LoginError::Other(e.to_string()),
    }
}

#[async_trait]
impl Login for VaeGram {
    async fn send_code(&mut self, phone: &str) -> Result<(), LoginError> {
        let builder = vaegram::Client::builder("rmlx-export", self.api_id, self.api_hash.as_str()).in_memory();
        let client =
            builder.device_model("RMLX").app_version(rmlx_engine::VERSION).connect().await.map_err(login_error)?;
        let client = self.client.insert(client);
        self.code_hash = client.send_code(phone).await.map_err(login_error)?.phone_code_hash;
        self.phone = phone.to_owned();
        Ok(())
    }

    async fn sign_in(&mut self, code: &str) -> Result<(), LoginError> {
        let client = self.client()?;
        match client.sign_in(&self.phone, &self.code_hash, code).await.map_err(login_error) {
            Err(LoginError::Password { .. }) => {
                Err(LoginError::Password { hint: client.get_password_hint().await.ok().flatten() })
            }
            other => other.map(drop),
        }
    }

    async fn check_password(&mut self, password: &str) -> Result<(), LoginError> {
        self.client()?.check_password(password).await.map(drop).map_err(login_error)
    }

    fn export(&self) -> Result<String, LoginError> {
        Ok(self.client()?.export_session_string())
    }

    async fn send_saved(&mut self, rendered: &Rendered) -> Result<(), LoginError> {
        self.client()?
            .send_message("me", crate::client::vaegram::text(rendered.pieces()))
            .await
            .map(drop)
            .map_err(login_error)
    }

    async fn close(&mut self) {
        if let Some(client) = self.client.take() {
            client.close().await;
        }
    }
}

struct Flow<'a> {
    ctx: &'a Ctx,
    tr: &'a Tr,
    chat: i64,
    user: i64,
    owner: UserId,
    name: String,
    at: Option<MessageRef>,
    command: &'a crate::client::transport::Message,
    collected: Vec<(String, String)>,
    wait: Duration,
}

impl Flow<'_> {
    fn t(&self, key: &str) -> String {
        self.tr.get(&format!("export.{key}"), &[])
    }

    fn screen(&self, body: Rendered) -> Rendered {
        let known = self.collected.iter().map(|(label, value)| (label.clone(), Rendered::new().code(value.as_str())));
        let account = (self.t("user"), Rendered::from(self.name.as_str()));
        let r = Rendered::title(self.t("title")).fields(std::iter::once(account).chain(known));
        r.plain("\n\n").plain(body)
    }

    fn prompt(&self, body: Rendered) -> Rendered {
        body.note(self.tr.get("export.time", &[("seconds", &self.wait.as_secs().to_string())]))
    }

    fn stopped(&self) -> Rendered {
        Rendered::title(self.t("stopped"))
    }

    fn with_stop(&self, r: Rendered) -> Rendered {
        r.row(button(self.t("cancel"), "export", "stop", "").map(|b| b.styled(ButtonStyle::Danger)))
    }

    async fn show(&mut self, rendered: Rendered) -> Result<(), HandlerError> {
        match self.at {
            Some(at) => self.ctx.transport.edit(at, &rendered).await?,
            None => {
                let at = self.ctx.reply(self.command, &rendered).await?;
                let expires = self.ctx.clock.now() + crate::ui::menu::MENU_LIFE;
                self.ctx.menus.open(at.chat.chat, at.id, Menu { area: "export", owner: Some(self.owner), expires });
                self.at = Some(at);
            }
        }
        Ok(())
    }

    async fn ask(&mut self, body: Rendered) -> Result<Option<String>, HandlerError> {
        self.show(self.with_stop(self.screen(body))).await?;
        let started = Instant::now();
        if let Some(answer) = self.ctx.waiters.next(self.chat, self.user, self.wait).await {
            self.ctx.transport.delete(answer.at).await?;
            return Ok(Some(answer.text));
        }
        let end =
            if started.elapsed() >= self.wait { self.stopped().note(self.t("timed_out")) } else { self.stopped() };
        self.end(end).await?;
        Ok(None)
    }

    async fn end(&mut self, body: Rendered) -> Result<(), HandlerError> {
        if let Some(at) = self.at {
            self.ctx.menus.close(at.chat.chat, at.id);
        }
        self.show(self.screen(body)).await
    }

    async fn fail(&mut self, key: &str) -> Result<(), HandlerError> {
        self.end(self.stopped().note(self.t(key))).await
    }

    async fn failed(&mut self, error: &LoginError) -> Result<(), HandlerError> {
        let key = match error {
            LoginError::Flood(wait) => {
                let wait = self.tr.get("export.flood", &[("wait", &wait.as_secs().to_string())]);
                return self.end(self.stopped().note(wait)).await;
            }
            LoginError::ApiId => "api_invalid",
            LoginError::Phone => "phone_invalid",
            LoginError::CodeInvalid => "otp_invalid",
            LoginError::CodeExpired => "otp_expired",
            LoginError::WrongPassword => "password_error",
            LoginError::Password { .. } | LoginError::Other(_) => return self.errored("sign_in_error", error).await,
        };
        self.fail(key).await
    }

    async fn errored(&mut self, key: &str, error: &LoginError) -> Result<(), HandlerError> {
        warn!(%error, "a session export stopped");
        self.end(Rendered::title(self.t(key)).note(self.tr.get("tg.refused.other", &[]))).await
    }
}

pub fn export_session(ctx: Arc<Ctx>, call: Call) -> Handled {
    let vaegram = |api_id, api_hash| -> Box<dyn Login> {
        Box::new(VaeGram { api_id, api_hash, client: None, phone: String::new(), code_hash: String::new() })
    };
    Box::pin(run(ctx, call, WAIT, vaegram))
}

async fn run(
    ctx: Arc<Ctx>,
    call: Call,
    wait: Duration,
    login: impl FnOnce(i32, String) -> Box<dyn Login> + Send,
) -> Result<(), HandlerError> {
    let tr = &call.tr;
    let Some(sender) = call.message.sender.clone().filter(|_| call.message.private) else {
        let refusal = Rendered::title(tr.get("export.pm_only", &[])).note(tr.get("export.pm_only_note", &[]));
        ctx.reply(&call.message, &refusal).await?;
        return Ok(());
    };
    if matches!(ctx.config.get("EXPORT_SESSION"), Some(OptionValue::Bool(false))) {
        let refusal = Rendered::title(tr.get("export.disabled", &[])).note(tr.get("export.disabled_note", &[]));
        ctx.reply(&call.message, &refusal).await?;
        return Ok(());
    }
    let api_id = match ctx.config.get("TELEGRAM_API") {
        Some(OptionValue::Int(id)) if id != 0 => i32::try_from(id).ok(),
        _ => None,
    };
    let api_hash = match ctx.config.get("TELEGRAM_HASH") {
        Some(OptionValue::Str(hash)) if !hash.is_empty() => Some(hash),
        _ => None,
    };
    let mut flow = Flow {
        ctx: &ctx,
        tr,
        chat: call.message.at.chat.chat,
        user: sender.id,
        owner: call.actor.user,
        name: sender.name,
        at: None,
        command: &call.message,
        collected: vec![],
        wait,
    };

    let (api_id, api_hash) = if let (Some(id), Some(hash)) = (api_id, api_hash) {
        flow.show(flow.with_stop(flow.screen(flow.t("from_config").into()))).await?;
        (id, hash)
    } else {
        let question = |flow: &Flow<'_>, key| flow.prompt(Rendered::from(flow.t(key)).note(flow.t("get_it")));
        let Some(id) = flow.ask(question(&flow, "send_api_id")).await? else { return Ok(()) };
        let Ok(id) = id.trim().parse::<i32>() else { return flow.fail("api_id_invalid").await };
        flow.collected.push((flow.t("api_id"), id.to_string()));
        let Some(hash) = flow.ask(question(&flow, "send_api_hash")).await? else { return Ok(()) };
        let hash = hash.trim().to_owned();
        if hash.chars().count() <= 30 {
            return flow.fail("api_hash_invalid").await;
        }
        (id, hash)
    };
    let masked: String = api_hash.chars().take(4).chain(api_hash.chars().skip(4).map(|_| '*')).collect();
    flow.collected = vec![(flow.t("api_id"), api_id.to_string()), (flow.t("api_hash"), masked)];

    let phone = loop {
        let question = Rendered::from(flow.t("send_phone")).note(Rendered::new().code("+14154566376"));
        let Some(phone) = flow.ask(flow.prompt(question)).await? else { return Ok(()) };
        let phone = phone.trim().to_owned();
        let question = Rendered::from(tr.get("export.is_correct", &[("phone", &phone)]));
        flow.collected.push((flow.t("phone"), phone.clone()));
        let Some(answer) = flow.ask(question).await? else { return Ok(()) };
        if matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
            break phone;
        }
        flow.collected.pop();
    };
    let mut login = login(api_id, api_hash);
    let done = log_in(&mut flow, login.as_mut(), &phone).await;
    login.close().await;
    done
}

async fn log_in(flow: &mut Flow<'_>, login: &mut dyn Login, phone: &str) -> Result<(), HandlerError> {
    if let Err(e) = login.send_code(phone).await {
        return flow.failed(&e).await;
    }
    let sent = Rendered::from(flow.t("otp_sent")).note(Rendered::new().code("1 2 3 4 5")).note(flow.t("retry"));
    let Some(code) = flow.ask(flow.prompt(sent)).await? else { return Ok(()) };
    let code: String = code.split_whitespace().collect();
    match login.sign_in(&code).await {
        Ok(()) => {}
        Err(LoginError::Password { hint }) => {
            let mut body = flow.prompt(flow.t("two_step").into());
            if let Some(hint) = hint.filter(|hint| !hint.is_empty()) {
                body = body.fields([(flow.t("hint"), hint)]);
            }
            let Some(password) = flow.ask(body).await? else { return Ok(()) };
            if let Err(e) = login.check_password(password.trim()).await {
                return flow.failed(&e).await;
            }
        }
        Err(e) => return flow.failed(&e).await,
    }
    let saved = login.export().map(|session| {
        Rendered::title(flow.t("generated"))
            .note(flow.t("secret"))
            .example(session)
            .note(flow.tr.get("export.via", &[("version", super::BUILD[2])]))
    });
    let sent = match saved {
        Ok(saved) => login.send_saved(&saved).await,
        Err(e) => Err(e),
    };
    if let Err(e) = sent {
        return flow.errored("export_error", &e).await;
    }
    flow.end(Rendered::title(flow.t("success")).note(flow.t("saved"))).await
}

pub fn export_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        ctx.transport.answer(press.callback.id, &Rendered::new(), false).await?;
        ctx.waiters.cancel(press.callback.message.chat.chat, press.callback.from.id);
        Ok(())
    })
}

#[cfg(test)]
mod tests;
