//! Tests of the SABnzbd options editor with a stopped fake SABnzbd: view, edit, default, refused names and sync.

use std::sync::Arc;
use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use rmlx_engine::registry::Registry;
use rmlx_types::{
    Accept, DaemonOptions, DownloadJob, Downloaded, Downloader, EngineHint, OptionValue, Provider, Settings, Source,
    TaskCtx, TaskError,
};

use crate::client::transport::{Message, MessageRef, Sent};
use crate::commands::settings::bot::{botset_press, bsetting};
use crate::testing::{Harness, OWNER, call, press, run, sent, user};
use crate::ui::render::{Action, Rendered};

const SERVERS: &str = "[{'name': 'main', 'host': 'news.example.com', 'username': 'u', 'password': 'p'}]";

struct FakeSab {
    live: Mutex<Vec<(String, String)>>,
    pushed: Mutex<Vec<(String, String)>>,
    synced: Mutex<bool>,
}

impl Provider for FakeSab {
    fn id(&self) -> &str {
        "sabnzbd"
    }
}

#[async_trait]
impl Downloader for FakeSab {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::No
    }

    async fn download(&self, _: &DownloadJob, _: &TaskCtx) -> Result<Downloaded, TaskError> {
        Err(TaskError::Cancelled)
    }

    fn daemon_options(&self) -> Option<&dyn DaemonOptions> {
        Some(self)
    }
}

#[async_trait]
impl DaemonOptions for FakeSab {
    async fn current(&self) -> Result<Vec<(String, String)>, TaskError> {
        Ok(self.live.lock().unwrap_or_else(PoisonError::into_inner).clone())
    }

    async fn apply(&self, options: &[(String, String)]) -> Result<(), TaskError> {
        *self.pushed.lock().unwrap_or_else(PoisonError::into_inner) = options.to_vec();
        Ok(())
    }

    async fn sync(&self) -> Result<(), TaskError> {
        *self.synced.lock().unwrap_or_else(PoisonError::into_inner) = true;
        Ok(())
    }
}

async fn harness(config: &str, live: &[(&str, &str)]) -> (Harness, Arc<FakeSab>) {
    let sab = Arc::new(FakeSab {
        live: Mutex::new(live.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()),
        pushed: Mutex::default(),
        synced: Mutex::new(false),
    });
    let mut downloaders: Registry<dyn Downloader> = Registry::new([]);
    downloaders.register(Arc::clone(&sab) as Arc<dyn Downloader>);
    (Harness::with_providers(config, downloaders, Registry::new([])).await, sab)
}

async fn open(h: &Harness) -> MessageRef {
    bsetting(h.ctx.clone(), call(h, OWNER, "bsetting", "").await).await.unwrap();
    *sent(&h.fake.take()[0]).0
}

async fn tap(h: &Harness, menu: MessageRef, data: &str) -> Vec<Sent> {
    run(&h.ctx, botset_press, press(h, OWNER, menu, data).await.unwrap()).await;
    h.fake.take()
}

async fn typed(h: &Harness, menu: MessageRef, data: &str, typed: &str) -> Vec<Sent> {
    let press = press(h, OWNER, menu, data).await.unwrap();
    let pressed = tokio::spawn(botset_press(h.ctx.clone(), press));
    let message =
        Message { sender: Some(user(OWNER)), ..Message::new(MessageRef { chat: menu.chat, id: 61 }, typed.to_owned()) };
    while h.ctx.waiters.offer(message.clone()).is_some() {
        tokio::task::yield_now().await;
    }
    pressed.await.unwrap().unwrap();
    h.fake.take()
}

fn edited(sent: &[Sent]) -> &Rendered {
    sent.iter().rev().find_map(|s| if let Sent::Edit { rendered, .. } = s { Some(rendered) } else { None }).unwrap()
}

fn answered(sent: &[Sent]) -> (String, bool) {
    sent.iter()
        .find_map(|s| match s {
            Sent::Answer { rendered, alert, .. } => Some((rendered.text(), *alert)),
            _ => None,
        })
        .unwrap()
}

fn payloads(rendered: &Rendered) -> Vec<String> {
    rendered
        .keyboard()
        .iter()
        .flatten()
        .map(|b| match &b.action {
            Action::Callback(d) => d.to_string(),
            _ => String::new(),
        })
        .collect()
}

const LIVE: &[(&str, &str)] = &[("bandwidth_max", "125M"), ("unwanted_extensions", ".rar")];

#[tokio::test]
async fn the_page_lists_the_keys_over_the_live_ones_with_their_callback_data() {
    let (h, _sab) = harness("SABNZBD_OPTIONS = [\"unwanted_extensions=.exe\"]", LIVE).await;
    let menu = open(&h).await;
    let out = tap(&h, menu, "botset:nzb:").await;
    let page = edited(&out);
    insta::assert_snapshot!("bset_nzb", page);
    let payloads = payloads(page);
    for data in ["ov:bandwidth_max", "ov:unwanted_extensions", "p:0:e", "srv:0:v", "sync"] {
        assert!(payloads.contains(&format!("botset:nzb:{data}")), "{payloads:?}");
    }
    let back = page.keyboard().iter().flatten().find(|b| b.text == "← Back").unwrap();
    assert!(matches!(&back.action, Action::Callback(d) if d.to_string() == "botset:root"), "{back:?}");
}

#[tokio::test]
async fn a_view_press_answers_the_stored_value_over_the_live_one() {
    let (h, _sab) = harness("SABNZBD_OPTIONS = [\"unwanted_extensions=.exe\"]", LIVE).await;
    let menu = open(&h).await;
    let out = tap(&h, menu, "botset:nzb:ov:unwanted_extensions").await;
    assert_eq!(answered(&out), (".exe".to_owned(), true), "{out:?}");
}

#[tokio::test]
async fn an_edit_stores_a_typed_python_list_in_sabnzbd_options() {
    let (h, sab) = harness("", LIVE).await;
    let menu = open(&h).await;
    let out = typed(&h, menu, "botset:nzb:oe:unwanted_extensions", "['.exe', '.info']").await;
    assert_eq!(
        h.ctx.config.get("SABNZBD_OPTIONS"),
        Some(OptionValue::List(vec![OptionValue::Str("unwanted_extensions=.exe,.info".into())])),
        "{out:?}"
    );
    assert_eq!(
        *sab.pushed.lock().unwrap_or_else(PoisonError::into_inner),
        vec![("unwanted_extensions".to_owned(), ".exe,.info".to_owned())]
    );
    assert!(edited(&out).text().contains("Tap an option to change it."), "{}", edited(&out).text());
    assert!(out.iter().any(|s| matches!(s, Sent::Delete(_))), "the typed message is taken: {out:?}");
}

#[tokio::test]
async fn a_name_the_allowlist_refuses_stores_nothing_and_the_page_says_so() {
    let (h, sab) = harness("SABNZBD_OPTIONS = [\"bandwidth_max=50M\"]", LIVE).await;
    let menu = open(&h).await;
    let out = typed(&h, menu, "botset:nzb:oe:script_dir", "x").await;
    let page = edited(&out).text();
    assert!(page.contains("script_dir can't be set here"), "{page}");
    assert_eq!(
        h.ctx.config.get("SABNZBD_OPTIONS"),
        Some(OptionValue::List(vec![OptionValue::Str("bandwidth_max=50M".into())]))
    );
    assert!(sab.pushed.lock().unwrap_or_else(PoisonError::into_inner).is_empty());
}

#[tokio::test]
async fn default_removes_the_key_from_the_stored_list() {
    let (h, _sab) = harness("SABNZBD_OPTIONS = [\"unwanted_extensions=.exe\", \"bandwidth_max=50M\"]", LIVE).await;
    let menu = open(&h).await;
    tap(&h, menu, "botset:nzb:d:unwanted_extensions").await;
    assert_eq!(
        h.ctx.config.get("SABNZBD_OPTIONS"),
        Some(OptionValue::List(vec![OptionValue::Str("bandwidth_max=50M".into())]))
    );
}

#[tokio::test]
async fn sync_without_servers_is_paused_and_with_them_the_daemon_takes_its_settings() {
    let (h, sab) = harness("", LIVE).await;
    let menu = open(&h).await;
    let paused = tap(&h, menu, "botset:nzb:sync").await;
    assert_eq!(answered(&paused), ("Add a Usenet server first.".into(), false));
    assert!(!*sab.synced.lock().unwrap_or_else(PoisonError::into_inner), "{paused:?}");

    let (h, sab) = harness(&format!("USENET_SERVERS = \"{SERVERS}\""), LIVE).await;
    let menu = open(&h).await;
    let started = tap(&h, menu, "botset:nzb:sync").await;
    assert_eq!(answered(&started), ("Syncing. This takes up to 2 seconds.".into(), true));
    assert!(*sab.synced.lock().unwrap_or_else(PoisonError::into_inner));
    assert!(edited(&started).text().starts_with("⧉ SABnzbd options"), "{}", edited(&started).text());
}
