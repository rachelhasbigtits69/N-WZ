//! Tests `/exportsession` with a scripted login: 2FA, bad codes, timeout, cancel and refusals.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_types::ChatRef;

use super::{Login, LoginError, export_press, run};
use crate::client::transport::{Message, MessageRef, Sent};
use crate::dispatch::handler::{Call, Ctx};
use crate::testing::{Harness, OWNER};
use crate::testing::{call, press, sent, user};
use crate::ui::render::Rendered;

const SAVED: &str = "saved ⧉ Your session string\nKeep it secret: it gives full access to your account.\n\
    VAE_session\nMade with RMLX 1.2.3";
const SHORT: Duration = Duration::from_secs(1);
const LONG: Duration = Duration::from_secs(5);
const CONFIG_API: &str = "TELEGRAM_API = 123456\nTELEGRAM_HASH = \"0123456789abcdef0123456789abcdef\"";

#[derive(Debug, Default)]
struct Script {
    password: Option<&'static str>,
    sign_in: Option<LoginError>,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Script {
    fn log(&self, call: String) {
        self.seen.lock().unwrap().push(call);
    }

    fn start(self) -> impl FnOnce(i32, String) -> Box<dyn Login> + Send {
        move |id, hash| {
            self.log(format!("new {id} {hash}"));
            Box::new(self)
        }
    }
}

#[async_trait]
impl Login for Script {
    async fn send_code(&mut self, phone: &str) -> Result<(), LoginError> {
        self.log(format!("send_code {phone}"));
        Ok(())
    }

    async fn sign_in(&mut self, code: &str) -> Result<(), LoginError> {
        self.log(format!("sign_in {code}"));
        match (self.sign_in.take(), self.password) {
            (Some(e), _) => Err(e),
            (None, Some(_)) => Err(LoginError::Password { hint: Some("pet".into()) }),
            (None, None) => Ok(()),
        }
    }

    async fn check_password(&mut self, password: &str) -> Result<(), LoginError> {
        self.log(format!("check_password {password}"));
        if Some(password) == self.password { Ok(()) } else { Err(LoginError::WrongPassword) }
    }

    fn export(&self) -> Result<String, LoginError> {
        Ok("VAE_session".into())
    }

    async fn send_saved(&mut self, text: &Rendered) -> Result<(), LoginError> {
        self.log(format!("saved {}", text.text()));
        Ok(())
    }

    async fn close(&mut self) {
        self.log("close".into());
    }
}

fn none() -> impl FnOnce(i32, String) -> Box<dyn Login> + Send {
    Script::default().start()
}

async fn pm(h: &Harness) -> Call {
    let mut c = call(h, OWNER, "exportsession", "").await;
    c.message.at.chat = ChatRef { chat: OWNER, thread: None };
    c.message.private = true;
    h.fake.add_message(c.message.clone());
    c
}

async fn say(ctx: &Ctx, id: i64, text: &str) {
    let mut m = Message::new(MessageRef { chat: ChatRef { chat: OWNER, thread: None }, id }, text);
    m.sender = Some(user(OWNER));
    for _ in 0..500 {
        if ctx.waiters.offer(m.clone()).is_none() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("nobody took {text:?}");
}

fn screens(sent: &[Sent]) -> (String, Vec<i64>) {
    let mut out = String::new();
    let mut deleted = vec![];
    for s in sent {
        match s {
            Sent::Delete(at) => deleted.push(at.id),
            other => out.push_str(&format!("{}\n", sent_of(other))),
        }
    }
    (out, deleted)
}

fn sent_of(s: &Sent) -> String {
    sent(s).1.to_string()
}

#[tokio::test]
async fn a_2fa_account_ends_with_its_session_in_saved_messages_and_each_input_is_deleted() {
    let h = Harness::new("").await;
    let script = Script { password: Some("hunter2"), ..Script::default() };
    let seen = Arc::clone(&script.seen);
    let flow = tokio::spawn(run(h.ctx.clone(), pm(&h).await, LONG, script.start()));
    say(&h.ctx, 11, "123456").await;
    say(&h.ctx, 12, "0123456789abcdef0123456789abcdef").await;
    say(&h.ctx, 13, "+14155550100").await;
    say(&h.ctx, 14, "no").await;
    say(&h.ctx, 15, "+14155550199").await;
    say(&h.ctx, 16, "yes").await;
    say(&h.ctx, 17, "1 2 3 4 5").await;
    say(&h.ctx, 18, " hunter2 ").await;
    flow.await.unwrap().unwrap();
    let (screens, deleted) = screens(&h.fake.take());
    assert_eq!(deleted, [11, 12, 13, 14, 15, 16, 17, 18]);
    assert_eq!(
        *seen.lock().unwrap(),
        [
            "new 123456 0123456789abcdef0123456789abcdef",
            "send_code +14155550199",
            "sign_in 12345",
            "check_password hunter2",
            SAVED,
            "close",
        ]
    );
    insta::assert_snapshot!("export_steps", screens);
}

#[tokio::test]
async fn a_wrong_and_an_expired_code_each_get_wzml_xs_message() {
    for (error, message) in [
        (LoginError::CodeInvalid, "This login code is wrong."),
        (LoginError::CodeExpired, "This login code is too old."),
    ] {
        let h = Harness::new(CONFIG_API).await;
        let script = Script { sign_in: Some(error), ..Script::default() };
        let seen = Arc::clone(&script.seen);
        let flow = tokio::spawn(run(h.ctx.clone(), pm(&h).await, LONG, script.start()));
        say(&h.ctx, 11, "+14155550100").await;
        say(&h.ctx, 12, "y").await;
        say(&h.ctx, 13, "12345").await;
        flow.await.unwrap().unwrap();
        let Some(Sent::Edit { rendered, .. }) = h.fake.take().pop() else { panic!() };
        assert!(rendered.text().contains(&format!("⧉ Stopped\n{message} ")), "{rendered}");
        assert!(rendered.keyboard().is_empty());
        assert_eq!(seen.lock().unwrap().last().map(String::as_str), Some("close"));
    }
}

#[tokio::test]
async fn a_wrong_password_and_an_unknown_error_are_told_without_telegrams_words() {
    for (sign_in, message) in [
        (None, "⧉ Stopped\nThis password is wrong."),
        (Some(LoginError::Other("SRP_ID_INVALID".into())), "⧉ Signing in failed\nTelegram refused this."),
    ] {
        let h = Harness::new(CONFIG_API).await;
        let wrong = sign_in.is_none();
        let script = Script { password: Some("hunter2"), sign_in, ..Script::default() };
        let flow = tokio::spawn(run(h.ctx.clone(), pm(&h).await, LONG, script.start()));
        say(&h.ctx, 11, "+14155550100").await;
        say(&h.ctx, 12, "y").await;
        say(&h.ctx, 13, "12345").await;
        if wrong {
            say(&h.ctx, 14, "hunter3").await;
        }
        flow.await.unwrap().unwrap();
        let Some(Sent::Edit { rendered, .. }) = h.fake.take().pop() else { panic!() };
        let text = rendered.text();
        assert!(text.contains(message) && !text.contains("_INVALID"), "{text}");
    }
}

#[tokio::test]
async fn the_config_api_skips_to_the_phone_and_a_timeout_ends_the_flow() {
    let h = Harness::new(CONFIG_API).await;
    run(h.ctx.clone(), pm(&h).await, SHORT, none()).await.unwrap();
    let (screens, _) = screens(&h.fake.take());
    insta::assert_snapshot!("export_timeout", screens);
}

#[tokio::test]
async fn cancel_ends_the_flow() {
    let h = Harness::new("").await;
    let flow = tokio::spawn(run(h.ctx.clone(), pm(&h).await, LONG, none()));
    let at = loop {
        if let Some(Sent::Send { at, .. }) = h.fake.take().first() {
            break *at;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(press(&h, 7, at, "export:stop").await.is_err(), "another user's Cancel");
    export_press(Arc::clone(&h.ctx), press(&h, OWNER, at, "export:stop").await.unwrap()).await.unwrap();
    flow.await.unwrap().unwrap();
    let [Sent::Answer { .. }, Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!() };
    assert!(rendered.text().ends_with("⧉ Stopped"), "{rendered}");
    assert!(rendered.keyboard().is_empty());
}

#[tokio::test]
async fn a_group_chat_and_export_session_off_are_refused() {
    let h = Harness::new("").await;
    run(h.ctx.clone(), call(&h, OWNER, "exportsession", "").await, SHORT, none()).await.unwrap();
    let [Sent::Send { rendered, .. }] = &h.fake.take()[..] else { panic!() };
    assert_eq!(rendered.text(), "⧉ Only in a private chat\nSend /exportsession to the bot in a private chat.");
    let h = Harness::new("EXPORT_SESSION = false").await;
    run(h.ctx.clone(), pm(&h).await, SHORT, none()).await.unwrap();
    let [Sent::Send { rendered, .. }] = &h.fake.take()[..] else { panic!() };
    assert!(rendered.text().starts_with("⧉ Session export is turned off\n"));
}
