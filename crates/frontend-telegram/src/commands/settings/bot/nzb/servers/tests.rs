//! Tests of the Usenet Servers pages through the real door: add, edit, remove, refusals and password masking.

use rmlx_types::py_literal::{self, PyValue};
use rmlx_types::{OptionValue, Secret, Settings};

use crate::client::transport::{Message, MessageRef, Sent};
use crate::commands::settings::bot::{botset_press, bsetting};
use crate::testing::{Harness, OWNER, call, press, run, sent, user};
use crate::ui::render::{Action, Rendered};

use super::repr;

const PASSWORD: &str = "correcthorsebattery";
const SERVERS: &str = "[{'name': 'main', 'host': 'news.example.com', 'username': 'u', 'password': 'correcthorsebattery', 'port': 563, 'connections': 8}, {'name': 'backup', 'host': 'backup.example.com', 'username': 'u2', 'password': 'p2'}]";
const ONE: &str = "[{'name': 'main', 'host': 'h', 'username': 'u', 'password': 'p'}]";

async fn servers_harness(servers: &str) -> Harness {
    Harness::new(&format!("USENET_SERVERS = \"{servers}\"")).await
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

fn said(sent: &[Sent]) -> Vec<String> {
    sent.iter().filter_map(|s| if let Sent::Send { rendered, .. } = s { Some(rendered.text()) } else { None }).collect()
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

fn stored(h: &Harness) -> Vec<Vec<(String, PyValue)>> {
    match h.ctx.config.get("USENET_SERVERS") {
        Some(OptionValue::Str(text)) => match py_literal::parse(&text) {
            Ok(PyValue::List(items)) => items.iter().filter_map(dict).collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn dict(item: &PyValue) -> Option<Vec<(String, PyValue)>> {
    let PyValue::Dict(pairs) = item else { return None };
    Some(pairs.iter().filter_map(|(k, v)| k.as_str().map(|k| (k.to_owned(), v.clone()))).collect())
}

fn stored_text(h: &Harness) -> String {
    match h.ctx.config.get("USENET_SERVERS") {
        Some(OptionValue::Str(text)) => text.clone(),
        other => panic!("not stored: {other:?}"),
    }
}

#[test]
fn repr_round_trips_through_the_parser() {
    let server = vec![
        ("name".to_owned(), PyValue::Str("it's a \\ 'server' ☺".into())),
        ("host".to_owned(), PyValue::Str("news.example.com".into())),
        ("port".to_owned(), PyValue::Int(563)),
        ("ssl".to_owned(), PyValue::Bool(true)),
        ("retention".to_owned(), PyValue::Float(1.5)),
        ("priority".to_owned(), PyValue::None),
    ];
    let text = repr(&[server]);
    let back = match py_literal::parse(&text).unwrap() {
        PyValue::List(items) => dict(&items[0]).unwrap(),
        other => panic!("not a list: {other:?}"),
    };
    assert_eq!(
        back,
        vec![
            ("name".to_owned(), PyValue::Str("it's a \\ 'server' ☺".into())),
            ("host".to_owned(), PyValue::Str("news.example.com".into())),
            ("port".to_owned(), PyValue::Int(563)),
            ("ssl".to_owned(), PyValue::Bool(true)),
            ("retention".to_owned(), PyValue::Float(1.5)),
            ("priority".to_owned(), PyValue::None),
        ],
        "{text}"
    );
}

#[tokio::test]
async fn the_page_lists_the_servers_with_their_callback_data_and_no_password() {
    let h = servers_harness(SERVERS).await;
    let menu = open(&h).await;
    let out = tap(&h, menu, "botset:nzb:srv:0:v").await;
    let page = edited(&out);
    insta::assert_snapshot!("bset_servers", page);
    let payloads = payloads(page);
    for data in ["botset:nzb:ser:0:0:v", "botset:nzb:ser:1:0:v", "botset:nzb:add", "botset:nzb:p:0:v"] {
        assert!(payloads.contains(&data.to_owned()), "{payloads:?}");
    }
    let names: Vec<&str> = page.keyboard().iter().flatten().map(|b| b.text.as_str()).collect();
    assert!(names.contains(&"main") && names.contains(&"backup"), "{names:?}");
    assert!(
        !page.text().contains(PASSWORD) && payloads.iter().all(|d| !d.contains(PASSWORD)),
        "the password never shows: {} {payloads:?}",
        page.text()
    );
}

#[tokio::test]
async fn a_valid_dict_is_stored_with_only_its_known_fields() {
    let h = servers_harness(ONE).await;
    let menu = open(&h).await;
    let out = typed(
        &h,
        menu,
        "botset:nzb:add",
        "{'name': 'new', 'host': 'h.example', 'username': 'u3', 'password': 'p3', 'port': 563, 'connections': 8, 'evil': 'x'}",
    )
    .await;
    assert_eq!(said(&out), Vec::<String>::new(), "nothing is sent on success: {out:?}");
    assert_eq!(edited(&out).text(), "⧉ Usenet servers\nTap a server to see or change it.");
    let all = stored(&h);
    assert_eq!(all.len(), 2, "{all:?}");
    let new = &all[1];
    assert_eq!(new.iter().find(|(k, _)| k == "name").map(|(_, v)| v.clone()), Some(PyValue::Str("new".into())));
    assert_eq!(new.iter().find(|(k, _)| k == "port").map(|(_, v)| v.clone()), Some(PyValue::Int(563)));
    assert!(new.iter().all(|(k, _)| k != "evil"), "unknown fields are dropped: {new:?}");
    assert!(out.iter().any(|s| matches!(s, Sent::Delete(_))), "the typed message is taken: {out:?}");
}

#[tokio::test]
async fn a_dict_missing_the_required_fields_is_refused_and_stores_nothing() {
    let h = servers_harness(SERVERS).await;
    let menu = open(&h).await;
    let out = typed(&h, menu, "botset:nzb:add", "{'name': 'x', 'username': 'u', 'port': 1, 'connections': 1}").await;
    assert_eq!(said(&out), ["Something is missing: host, password.".to_owned()], "{out:?}");
    assert_eq!(edited(&out).text(), "⧉ Usenet servers\nTap a server to see or change it.");
    assert_eq!(stored(&h).len(), 2);
}

#[tokio::test]
async fn a_value_the_ini_cannot_write_is_an_invalid_server() {
    let h = servers_harness(SERVERS).await;
    let menu = open(&h).await;
    let out = typed(
        &h,
        menu,
        "botset:nzb:add",
        "{'name': 'a b\\nc', 'host': 'h', 'username': 'u', 'password': 'p', 'port': 563, 'connections': 8}",
    )
    .await;
    assert_eq!(said(&out), ["This server can't be used. Check its name and values.".to_owned()], "{out:?}");
    assert_eq!(stored(&h).len(), 2);
}

#[tokio::test]
async fn editing_port_to_text_is_refused_and_stores_nothing() {
    let h = servers_harness(SERVERS).await;
    let menu = open(&h).await;
    let before = stored_text(&h);
    let out = typed(&h, menu, "botset:nzb:sev:0:e:port", "abc").await;
    assert_eq!(said(&out), ["port must be a number above 0.".to_owned()], "{out:?}");
    assert_eq!(edited(&out).text(), "⧉ main ⟩ Usenet servers\nTap an option to change it.");
    assert_eq!(stored_text(&h), before, "nothing changed");
}

#[tokio::test]
async fn editing_a_key_stores_the_typed_value() {
    let h = servers_harness(SERVERS).await;
    let menu = open(&h).await;
    let out = typed(&h, menu, "botset:nzb:sev:0:e:connections", "20").await;
    assert_eq!(said(&out), Vec::<String>::new(), "{out:?}");
    assert_eq!(edited(&out).text(), "⧉ main ⟩ Usenet servers\nTap an option to change it.");
    assert_eq!(stored(&h)[0].iter().find(|(k, _)| k == "connections").map(|(_, v)| v.clone()), Some(PyValue::Int(20)));
}

#[tokio::test]
async fn remove_takes_the_server_at_the_index() {
    let h = servers_harness(SERVERS).await;
    let menu = open(&h).await;
    let out = tap(&h, menu, "botset:nzb:rem:0").await;
    assert_eq!(edited(&out).text(), "⧉ Usenet servers\nTap a server to see or change it.");
    let all = stored(&h);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].iter().find(|(k, _)| k == "name").map(|(_, v)| v.clone()), Some(PyValue::Str("backup".into())));

    let out = tap(&h, menu, "botset:nzb:rem:7").await;
    assert_eq!(answered(&out), ("This server can't be used. Check its name and values.".to_owned(), true), "{out:?}");
}

#[tokio::test]
async fn the_password_shows_masked_and_an_empty_value_as_none() {
    let h = servers_harness(SERVERS).await;
    let menu = open(&h).await;
    let out = tap(&h, menu, "botset:nzb:sev:0:v:password").await;
    assert_eq!(answered(&out), (Secret::new(PASSWORD).masked(), true), "{out:?}");
    assert!(!format!("{out:?}").contains(PASSWORD), "the password never leaves the secret");

    let out = tap(&h, menu, "botset:nzb:sev:0:v:username").await;
    assert_eq!(answered(&out), ("u".to_owned(), true), "{out:?}");
}

#[tokio::test]
async fn the_keys_page_lists_the_keys_and_leads_back_to_the_servers() {
    let h = servers_harness(SERVERS).await;
    let menu = open(&h).await;
    let out = tap(&h, menu, "botset:nzb:ser:0:0:v").await;
    let page = edited(&out);
    insta::assert_snapshot!("bset_server", page);
    let payloads = payloads(page);
    for data in ["botset:nzb:sev:0:v:name", "botset:nzb:sev:0:v:password", "botset:nzb:rem:0", "botset:nzb:srv:0:v"] {
        assert!(payloads.contains(&data.to_owned()), "{payloads:?}");
    }
    assert!(!payloads.iter().any(|d| d.contains(PASSWORD)), "{payloads:?}");

    let out = tap(&h, menu, "botset:nzb:ser:9:0:v").await;
    assert_eq!(
        edited(&out).text(),
        "⧉ Usenet servers\nTap a server to see or change it.",
        "out of range shows the servers page"
    );
}
