//! Tests that text stays plain, UTF-16 entity offsets, trimming, clipping, translation fallback and refusal replies.

use std::sync::Arc;

use rmlx_engine::access::gates::Refusal;
use rmlx_engine::config::i18n::I18n;
use rmlx_engine::core::CoreError;
use rmlx_types::{OptionValue, Settings};

use super::{Button, Entity, Kind, Rendered, Tr, error, untold};
use crate::client::transport::TransportError;
use crate::dispatch::callback::Data;

struct Lang(&'static str);

impl Settings for Lang {
    fn get(&self, key: &str) -> Option<OptionValue> {
        (key == "DEFAULT_LANG").then(|| OptionValue::Str(self.0.into()))
    }
}

fn tr(lang: &'static str) -> Tr {
    Tr::new(Arc::new(I18n::embedded().unwrap()), &Lang(lang))
}

fn entity(kind: Kind, offset: usize, length: usize) -> Entity {
    Entity { kind, offset, length }
}

#[test]
fn markup_in_text_stays_text() {
    let link = "<a href=x>y</a> **z** [a](b)";
    let r = Rendered::new().plain(link).plain(String::from("<b>"));
    assert_eq!((r.text(), r.entities()), (format!("{link}<b>"), vec![]));
    let r = Rendered::new().bold(link);
    assert_eq!((r.text(), r.entities()), (link.to_owned(), vec![entity(Kind::Bold, 0, 28)]));
}

#[test]
fn entities_count_utf16_units_and_nest_as_vaegram_orders_them() {
    let r = Rendered::new()
        .plain("😀 ")
        .bold(Rendered::new().plain("é").italic("😀"))
        .link("x", "https://a.b")
        .blockquote(Rendered::new().code("c"), true);
    assert_eq!(r.text(), "😀 é😀xc");
    assert_eq!(
        r.entities(),
        [
            entity(Kind::Bold, 3, 3),
            entity(Kind::Italic, 4, 2),
            entity(Kind::Link("https://a.b".into()), 6, 1),
            entity(Kind::Code, 7, 1),
            entity(Kind::Blockquote { expandable: true }, 7, 1),
        ]
    );
}

#[test]
fn whitespace_is_trimmed_as_vaegram_sends_it() {
    let r = Rendered::new().plain("\n ").bold(" hi").plain(" ").italic("x").plain("  \n").bold("\n");
    assert_eq!(r.text(), " hi x");
    assert_eq!(r.entities(), [entity(Kind::Bold, 0, 3), entity(Kind::Italic, 4, 1)]);
    assert_eq!(Rendered::new().plain(" \n").text(), "");
}

#[test]
fn the_users_language_is_used_and_english_fills_gaps() {
    assert_eq!(tr("bn").lang(), "bn");
    assert_eq!(tr("en").get("core.no_task", &[]), "This task doesn't exist or is already done.");
    assert_eq!(tr("bn").get("nope.missing", &[]), "nope.missing");
}

#[test]
fn commands_in_a_text_carry_the_bots_suffix() {
    struct Suffix(&'static str);
    impl Settings for Suffix {
        fn get(&self, key: &str) -> Option<OptionValue> {
            (key == "CMD_SUFFIX").then(|| OptionValue::Str(self.0.into()))
        }
    }
    let text = |suffix, key: &str, args: &[(&str, &str)]| {
        Tr::new(Arc::new(I18n::embedded().unwrap()), &Suffix(suffix)).get(key, args)
    };
    assert_eq!(text("", "tg_bset.restart", &[]), "A change here works after /restart.");
    assert_eq!(text("1", "tg_bset.restart", &[]), "A change here works after /restart1.");
    let example = text("1", "tg_status.cancel.example", &[("suffix", "1")]);
    assert_eq!(example, "/cancel1 12", "a text that adds it itself");
}

#[test]
fn a_failed_telegram_call_is_told_in_words() {
    let told = |error| untold(&tr("en"), &error);
    let wait = told(TransportError::Flood(std::time::Duration::from_secs(30)));
    assert_eq!(wait, "Telegram asks the bot to wait 30 s. Try again after that.");
    assert!(told(TransportError::Gone).starts_with("The bot can't open that chat or message."));
    assert_eq!(told(TransportError::Failed("X_INVALID".into())), "Telegram refused this. Try again later.");
}

#[test]
fn a_refused_operation() {
    let refused = CoreError::Refused(Refusal {
        key: "gate.time_interval",
        args: vec![("seconds", "30".into())],
        links: vec![("Join RMLX".into(), "https://t.me/rmlx".into())],
    });
    insta::assert_snapshot!("refused", error(&tr("en"), &refused));
    let r = Rendered::new()
        .bold("Join")
        .row([Button::url("Channel", "https://t.me/x"), Button::callback("Close", Data::parse("x:close").unwrap())])
        .document("a.txt", vec![1]);
    insta::assert_snapshot!("buttons_and_document", r);
}

#[test]
fn a_text_over_the_limit_is_cut_and_keeps_its_markup_and_buttons() {
    let r = Rendered::new().bold("abc").plain("😀😀").code("tail");
    assert_eq!(r.fitting(11), r.pieces(), "11 units fit as they are");
    let cut = Rendered { pieces: r.fitting(7).into_owned(), ..Rendered::new() };
    assert_eq!(cut.text(), "abc😀…");
    assert_eq!(cut.entities(), [entity(Kind::Bold, 0, 3)]);
}

#[test]
fn a_link_to_this_computer_is_text_because_telegram_refuses_the_button() {
    let message = Rendered::from("Hi").row([
        Button::url("Sign in", "http://localhost:8081/login/a"),
        Button::url("Site", "https://localhost.example/"),
    ]);
    let sent = message.reachable();
    assert_eq!(sent.text(), "Hi\n\nSign in:\nhttp://localhost:8081/login/a");
    assert_eq!(sent.keyboard(), [vec![Button::url("Site", "https://localhost.example/")]]);
    let public = Rendered::from("Hi").row([Button::url("Sign in", "https://rmlx.example/login/a")]);
    assert_eq!(*public.reachable(), public);
}
