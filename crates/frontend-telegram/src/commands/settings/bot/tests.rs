//! Tests `/bsetting`: role limits, the switch and limit pages, proxies, private file uploads and the
//! JDownloader sync alert.

use rmlx_types::pages::{LIMITS, ON_OFF};
use rmlx_types::{OptionValue, Settings, settings};

use crate::client::transport::{Document, Message, MessageRef, Sent};
use crate::testing::{Harness, OWNER, call, flat, press, run, sent, user};
use crate::ui::render::{Media, Rendered};

use super::{botset_press, bsetting};

const SUDO: i64 = 7;

async fn open(h: &Harness, from: i64) -> MessageRef {
    bsetting(h.ctx.clone(), call(h, from, "bsetting", "").await).await.unwrap();
    *sent(&h.fake.take()[0]).0
}

async fn tap(h: &Harness, from: i64, menu: MessageRef, data: &str) -> Vec<Sent> {
    run(&h.ctx, botset_press, press(h, from, menu, data).await.unwrap()).await;
    h.fake.take()
}

fn edited(sent: &[Sent]) -> &Rendered {
    sent.iter().find_map(|s| if let Sent::Edit { rendered, .. } = s { Some(rendered) } else { None }).unwrap()
}

fn edited_last(sent: &[Sent]) -> &Rendered {
    sent.iter().rev().find_map(|s| if let Sent::Edit { rendered, .. } = s { Some(rendered) } else { None }).unwrap()
}

fn buttons(rendered: &Rendered) -> Vec<String> {
    rendered.keyboard().iter().flatten().map(|b| b.text.clone()).collect()
}

#[tokio::test]
async fn sudo_sees_an_owner_key_read_only_and_core_refuses_a_forged_reset() {
    let long = "x".repeat(300);
    let h = Harness::new(&format!("SUDO_USERS = [{SUDO}]\nAUTHOR_NAME = \"{long}\"")).await;
    let menu = open(&h, SUDO).await;

    let page = tap(&h, SUDO, menu, "botset:key:SUDO_USERS").await;
    let shown = buttons(edited(&page));
    assert!(!shown.iter().any(|b| b == "Change" || b == "Reset"), "{shown:?}");

    let refused = tap(&h, SUDO, menu, "botset:reset:SUDO_USERS").await;
    assert!(
        edited(&refused).text().starts_with("⧉ SUDO_USERS\nOnly the owner can do this."),
        "{}",
        edited(&refused).text()
    );
    assert!(h.ctx.config.get("SUDO_USERS").is_some(), "the forged press changed nothing");

    let file = tap(&h, SUDO, menu, "botset:show:AUTHOR_NAME").await;
    let document = file.iter().find_map(|s| match s {
        Sent::Send { rendered, .. } => rendered.media(),
        _ => None,
    });
    assert!(
        matches!(document, Some(Media::Document { name, data }) if name == "AUTHOR_NAME.txt" && data.len() == 300),
        "{file:?}"
    );
}

#[tokio::test]
async fn the_switches_and_limits_pages_list_every_declared_key_of_pages_rs() {
    let h = Harness::new("DISABLE_LEECH = true\nLEECH_LIMIT = 5").await;
    bsetting(h.ctx.clone(), call(&h, OWNER, "bsetting", "").await).await.unwrap();
    insta::assert_snapshot!("bset_root", sent(&h.fake.take()[0]).1);
    let menu = open(&h, OWNER).await;
    insta::assert_snapshot!("bset_features", edited(&tap(&h, OWNER, menu, "botset:onoff").await));
    insta::assert_snapshot!("bset_limits", edited(&tap(&h, OWNER, menu, "botset:lim:0").await));
    let switches = buttons(edited(&tap(&h, OWNER, menu, "botset:onoff").await));
    let toggles: Vec<_> = switches.iter().filter(|b| *b != "← Back" && *b != "✕ Close").collect();
    assert_eq!(toggles.len(), ON_OFF.len(), "{switches:?}");
    assert!(toggles.contains(&&"⬠ Leech".to_owned()) && toggles.contains(&&"⬟ Mirror".to_owned()), "{toggles:?}");

    let declared = |k: &str| settings().iter().any(|s| s.key == k);
    let mut listed = Vec::new();
    for start in ["0", "10", "20"] {
        let page = tap(&h, OWNER, menu, &format!("botset:lim:{start}")).await;
        let page = edited(&page);
        if start == "0" {
            assert!(flat(&page.text()).contains("Leech 5 GB"), "{}", page.text());
        }
        listed.extend(
            buttons(page)
                .into_iter()
                .filter(|b| !["← Back", "✕ Close", "←", "→"].contains(&b.as_str()) && !b.ends_with("/3")),
        );
    }
    assert!(listed.iter().chain(&switches).all(|label| !label.contains("tg_bset")), "{listed:?} {switches:?}");
    assert_eq!(listed.len(), LIMITS.iter().filter(|(k, _)| declared(k)).count(), "{listed:?}");
}

async fn answer_wait(h: &Harness, from: i64, menu: MessageRef, data: &str, message: Message) -> Vec<Sent> {
    let press = press(h, from, menu, data).await.unwrap();
    let pressed = tokio::spawn(botset_press(h.ctx.clone(), press));
    while h.ctx.waiters.offer(message.clone()).is_some() {
        tokio::task::yield_now().await;
    }
    pressed.await.unwrap().unwrap();
    h.fake.take()
}

#[tokio::test]
async fn private_files_take_only_their_names_and_deleting_accounts_turns_service_accounts_off() {
    let h = Harness::new("USE_SERVICE_ACCOUNTS = true").await;
    let menu = open(&h, OWNER).await;
    for (id, name) in [(60, "../x"), (61, "evil.sh")] {
        let at = MessageRef { chat: menu.chat, id };
        let document = Document { name: Some(name.into()), mime: None, size: 3, duration: 0 };
        let upload = Message { sender: Some(user(OWNER)), document: Some(document), ..Message::new(at, "") };
        h.fake.add_file(at, b"abc".to_vec());
        let page = answer_wait(&h, OWNER, menu, "botset:pedit", upload).await;
        let text = edited_last(&page).text();
        assert!(text.contains(&format!("⧉ {name}\nThe bot doesn't store a file of that name.")), "{text}");
        assert!(page.contains(&Sent::Delete(at)), "the upload is deleted after it is read");
    }
    assert_eq!(h.ctx.core.bot_file("evil.sh").await.unwrap(), None);

    let delete =
        Message { sender: Some(user(OWNER)), ..Message::new(MessageRef { chat: menu.chat, id: 62 }, "accounts.zip") };
    answer_wait(&h, OWNER, menu, "botset:pedit", delete).await;
    assert_eq!(h.ctx.config.get("USE_SERVICE_ACCOUNTS"), Some(OptionValue::Bool(false)));
}

#[tokio::test]
async fn a_switch_read_only_at_start_says_it_needs_a_restart() {
    let h = Harness::new("").await;
    let menu = open(&h, OWNER).await;
    for (key, said) in [("DISABLE_PLUGINS", true), ("DISABLE_LEECH", false)] {
        let page = tap(&h, OWNER, menu, &format!("botset:tog:{key}:on")).await;
        assert_eq!(h.ctx.config.get(key), Some(OptionValue::Bool(true)));
        assert_eq!(edited(&page).text().contains("A change here works after /restart."), said, "{key}");
    }
}

#[tokio::test]
async fn an_empty_first_line_keeps_each_proxy_with_its_helper() {
    let h = Harness::new("").await;
    let menu = open(&h, OWNER).await;
    let at = MessageRef { chat: menu.chat, id: 63 };
    let typed = Message { sender: Some(user(OWNER)), ..Message::new(at, "\nsocks5://h:1\n") };
    answer_wait(&h, OWNER, menu, "botset:edit:HELPER_BOT_PROXIES", typed).await;
    assert_eq!(h.ctx.config.get("HELPER_BOT_PROXIES"), Some(OptionValue::Str("\nsocks5://h:1".into())));
}

#[tokio::test]
async fn the_jdownloader_sync_button_answers_with_an_alert_before_it_syncs() {
    let h = Harness::new("").await;
    let menu = open(&h, OWNER).await;
    let page = tap(&h, OWNER, menu, "botset:syncjd").await;
    let alert = page.iter().find_map(|s| match s {
        Sent::Answer { rendered, alert: true, .. } => Some(rendered.text()),
        _ => None,
    });
    assert_eq!(alert.as_deref(), Some("Syncing. JDownloader restarts, which takes up to 10 seconds."));
    let Some(Sent::Send { rendered, .. }) = page.last() else { panic!("the failed sync is told: {page:?}") };
    assert!(rendered.text().starts_with("⧉ JDownloader was not synced\n"), "{rendered}");
}

#[tokio::test]
async fn a_switched_off_daemon_has_no_button() {
    let root = async |config: &str| {
        let h = Harness::new(config).await;
        bsetting(h.ctx.clone(), call(&h, OWNER, "bsetting", "").await).await.unwrap();
        buttons(sent(&h.fake.take()[0]).1)
    };
    let has = |shown: &[String]| ["SABnzbd", "Sync JDownloader"].map(|name| shown.iter().any(|b| b == name));
    assert_eq!(has(&root("DISABLE_NZB = true\nDISABLE_JD = false").await), [false, true]);
    assert_eq!(has(&root("DISABLE_NZB = false\nDISABLE_JD = true").await), [true, false]);
}

async fn prompt(h: &Harness, menu: MessageRef, data: &str) -> Rendered {
    let pressed = tokio::spawn(botset_press(h.ctx.clone(), press(h, OWNER, menu, data).await.unwrap()));
    loop {
        tokio::task::yield_now().await;
        let sent = h.fake.take();
        if sent.iter().any(|s| matches!(s, Sent::Edit { .. })) {
            pressed.abort();
            return edited(&sent).clone();
        }
    }
}

#[tokio::test]
async fn the_list_turns_around_and_a_setting_says_what_to_send() {
    let h = Harness::new("LEECH_PREFIX = \"[a]\"\nBOT_PM = true").await;
    let menu = open(&h, OWNER).await;
    insta::assert_snapshot!("bset_list", edited(&tap(&h, OWNER, menu, "botset:var:0").await));
    insta::assert_snapshot!("bset_jump", edited(&tap(&h, OWNER, menu, "botset:var:all").await));
    insta::assert_snapshot!("bset_switch", edited(&tap(&h, OWNER, menu, "botset:key:BOT_PM").await));
    insta::assert_snapshot!("bset_key", edited(&tap(&h, OWNER, menu, "botset:key:LEECH_PREFIX").await));
    insta::assert_snapshot!("bset_edit", prompt(&h, menu, "botset:edit:LEECH_PREFIX").await);
    insta::assert_snapshot!("bset_files", edited(&tap(&h, OWNER, menu, "botset:priv").await));
    insta::assert_snapshot!("bset_new_file", prompt(&h, menu, "botset:pnew").await);
    let far = tap(&h, OWNER, menu, &format!("botset:var:{}", usize::MAX)).await;
    assert!(edited(&far).text().starts_with("⧉ All settings"), "a forged page number is harmless");
}
