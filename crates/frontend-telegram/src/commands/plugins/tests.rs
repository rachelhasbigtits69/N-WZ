//! Tests of the plugin menu views, marketplace paging, sudo installs awaiting approval, and disabled plugins.

use std::sync::{Arc, Mutex};

use rmlx_types::PluginState;

use super::testing::{FakePlugins, entry, plugin};
use super::{plugins, plugins_press};
use crate::client::transport::{Document, Message, MessageRef, Sent};
use crate::testing::{CHAT, Harness, OWNER, call, flat, press, run, sent, user};

const SUDO: i64 = 7;

async fn harness(fake: FakePlugins) -> Harness {
    Harness::with_plugins("SUDO_USERS = [7]", Arc::new(fake)).await
}

async fn open(h: &Harness, from: i64) -> MessageRef {
    plugins(h.ctx.clone(), call(h, from, "plugins", "").await).await.unwrap();
    *sent(&h.fake.take()[0]).0
}

async fn shows(h: &Harness, from: i64, at: MessageRef, data: &str) -> String {
    run(&h.ctx, plugins_press, press(h, from, at, data).await.unwrap()).await;
    let edits: Vec<String> =
        h.fake.take().iter().filter(|s| matches!(s, Sent::Edit { .. })).map(|s| sent(s).1.to_string()).collect();
    edits.last().cloned().unwrap_or_default()
}

async fn upload(h: &Harness, from: i64, at: MessageRef, archive: &[u8]) -> Vec<Sent> {
    let pressed = press(h, from, at, "plugins:upload").await.unwrap();
    let task = tokio::spawn(plugins_press(h.ctx.clone(), pressed));
    let mut message = Message::new(MessageRef { chat: CHAT, id: 77 }, "");
    message.sender = Some(user(from));
    message.document =
        Some(Document { name: Some("plugin.zip".into()), mime: None, size: archive.len() as u64, duration: 0 });
    h.fake.add_message(message.clone());
    h.fake.add_file(message.at, archive.to_vec());
    while h.ctx.waiters.offer(message.clone()).is_some() {
        tokio::task::yield_now().await;
    }
    task.await.unwrap().unwrap();
    h.fake.take()
}

async fn asked(h: &Harness, at: MessageRef, data: &str) -> String {
    let task = tokio::spawn(plugins_press(h.ctx.clone(), press(h, OWNER, at, data).await.unwrap()));
    let mut done = Vec::new();
    while !done.iter().any(|s| matches!(s, Sent::Edit { .. })) {
        tokio::task::yield_now().await;
        done.extend(h.fake.take());
    }
    task.abort();
    last_edit(&done)
}

fn last_edit(done: &[Sent]) -> String {
    sent(done.iter().rfind(|s| matches!(s, Sent::Edit { .. })).unwrap()).1.to_string()
}

#[tokio::test]
async fn the_main_view_the_list_with_a_failed_plugin_and_a_plugins_view_for_owner_and_sudo() {
    let installed = vec![
        plugin("imdb", PluginState::Disabled),
        plugin("anilist", PluginState::Enabled),
        plugin("speedtest", PluginState::Failed("the speedtest tool isn't installed".into())),
        plugin("echo", PluginState::Unapproved),
    ];
    let h = harness(FakePlugins { installed: Mutex::new(installed), market: vec![entry("imdb", "1.2.0", true)] }).await;
    plugins(h.ctx.clone(), call(&h, OWNER, "plugins", "").await).await.unwrap();
    let [main] = &h.fake.take()[..] else { panic!() };
    let (at, main) = sent(main);
    insta::assert_snapshot!("plugins_main", main);
    insta::assert_snapshot!("plugins_list", shows(&h, OWNER, *at, "plugins:list").await);
    insta::assert_snapshot!("plugins_view_owner", shows(&h, OWNER, *at, "plugins:view:imdb").await);
    insta::assert_snapshot!("plugins_settings", shows(&h, OWNER, *at, "plugins:cfg:imdb").await);
    insta::assert_snapshot!("plugins_confirm", shows(&h, OWNER, *at, "plugins:rmask:imdb").await);
    insta::assert_snapshot!("plugins_ask", asked(&h, *at, "plugins:cfge:imdb:0").await);
    insta::assert_snapshot!("plugins_gone", shows(&h, OWNER, *at, "plugins:view:gone").await);
    let at = open(&h, SUDO).await;
    insta::assert_snapshot!("plugins_view_sudo", shows(&h, SUDO, at, "plugins:view:imdb").await);
}

#[tokio::test]
async fn the_marketplace_shows_six_to_a_page() {
    let market = (1..=8).map(|i| entry(&format!("plugin{i}"), "1.0.0", i == 2)).collect();
    let h = harness(FakePlugins { market, ..FakePlugins::default() }).await;
    let at = open(&h, SUDO).await;
    insta::assert_snapshot!("plugins_market", shows(&h, SUDO, at, "plugins:mkt:0").await);
    insta::assert_snapshot!("plugins_entry", shows(&h, SUDO, at, "plugins:show:plugin2").await);
    insta::assert_snapshot!("plugins_rejected", shows(&h, SUDO, at, "plugins:get:gone").await);
}

#[tokio::test]
async fn a_sudo_users_upload_installs_disabled_and_the_owner_gets_the_card() {
    let h = harness(FakePlugins::default()).await;
    let at = open(&h, SUDO).await;
    insta::assert_snapshot!("plugins_install", shows(&h, SUDO, at, "plugins:install").await);
    insta::assert_snapshot!("plugins_pick", last_edit(&upload(&h, SUDO, at, b"two").await));
    let done = upload(&h, SUDO, at, b"zip").await;
    let Some(Sent::Send { at: card_at, rendered: card, .. }) =
        done.iter().find(|s| matches!(s, Sent::Send { at, .. } if at.chat.chat == OWNER))
    else {
        panic!("{done:?}")
    };
    insta::assert_snapshot!("plugins_card", card);
    insta::assert_snapshot!("plugins_installed", last_edit(&done));
    assert!(press(&h, SUDO, *card_at, "plugins:approve:echo").await.is_err(), "the card is the owner's");
    assert!(flat(&shows(&h, OWNER, *card_at, "plugins:approve:echo").await).contains("State ⬟ On"));
}

#[tokio::test]
async fn with_plugins_switched_off_the_menu_says_so_and_refuses_changes() {
    let h = Harness::new("DISABLE_PLUGINS = true").await;
    plugins(h.ctx.clone(), call(&h, OWNER, "plugins", "").await).await.unwrap();
    let [main] = &h.fake.take()[..] else { panic!() };
    let (at, main) = sent(main);
    assert!(main.text().ends_with("Plugins are off. Turn them on in /bsetting, Features."), "{main}");
    run(&h.ctx, plugins_press, press(&h, OWNER, *at, "plugins:install").await.unwrap()).await;
    let [Sent::Answer { rendered, alert: true, .. }] = &h.fake.take()[..] else { panic!() };
    assert_eq!(rendered.text(), "Plugins are off. Turn them on in /bsetting, Features.");
}
