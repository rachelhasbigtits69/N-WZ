//! The one message type every send, edit and answer goes through; outside text enters only as plain text, so it can't
//! become markup. `Rendered`: styled pieces, buttons, photo or document; `text`, `entities`: what Telegram gets, in
//! UTF-16 units; `fitting`: clips to the length limit; `reachable`: links to this computer as text, as Telegram refuses
//! them in buttons; `Button`: callback, URL or WebApp, red for ✕ and blue for ← and ⟳; `tap`: one inside the text,
//! which `taps` lists for messages that can't show it there; `heading`, `rule`: a title and a line; `Tr`: translated
//! text in a user's language, its commands with the bot's suffix; `error`: a core refusal's reply; `untold`: what a
//! failed Telegram call means to a user, its raw error only logged.

use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

use rmlx_engine::config::i18n::{I18n, I18nError};
use rmlx_engine::core::CoreError;
use rmlx_telegram::markup::{Markup, Style};
use rmlx_types::{OptionValue, Settings, TaskError};
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::client::transport::{Message, TransportError, User};
use crate::dispatch::callback::Data;
use crate::settings::{suffixed, text_setting};
use crate::ui::format::size;

const LOCAL: [&str; 4] = ["http://localhost", "https://localhost", "http://127.0.0.1", "https://127.0.0.1"];

pub(crate) fn local(url: &str) -> bool {
    LOCAL
        .iter()
        .any(|start| url.strip_prefix(start).is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/', '?'])))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Bold,
    Italic,
    Underline,
    Strike,
    Spoiler,
    Code,
    Pre(String),
    Link(String),
    Mention(i64),
    Blockquote { expandable: bool },
    Heading,
    Rule,
    Tap(Action, ButtonStyle),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Piece {
    Plain(String),
    Styled(Kind, Vec<Piece>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entity {
    pub kind: Kind,
    pub offset: usize,
    pub length: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Button {
    pub text: String,
    pub action: Action,
    pub style: ButtonStyle,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ButtonStyle {
    #[default]
    Default,
    Primary,
    Success,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Callback(Data),
    Url(String),
    WebApp(String),
}

impl Button {
    #[must_use]
    pub fn callback(text: impl Into<String>, data: Data) -> Self {
        let text = text.into();
        let style = match text.split_once(' ') {
            Some(("✕", _)) => ButtonStyle::Danger,
            Some(("←" | "⟳", _)) => ButtonStyle::Primary,
            _ => ButtonStyle::Default,
        };
        Self { text, action: Action::Callback(data), style }
    }

    #[must_use]
    pub fn url(text: impl Into<String>, url: impl Into<String>) -> Self {
        Self { text: text.into(), action: Action::Url(url.into()), style: ButtonStyle::Default }
    }

    #[must_use]
    pub fn web_app(text: impl Into<String>, url: impl Into<String>) -> Self {
        Self { text: text.into(), action: Action::WebApp(url.into()), style: ButtonStyle::Default }
    }

    #[must_use]
    pub fn styled(self, style: ButtonStyle) -> Self {
        Self { style, ..self }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Media {
    Document { name: String, data: Vec<u8> },
    Photo(Photo),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Photo {
    Url(String),
    Id(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Widget {
    NoPreview,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rendered {
    pieces: Vec<Piece>,
    keyboard: Vec<Vec<Button>>,
    media: Option<Media>,
    widgets: Vec<Widget>,
}

fn units(pieces: &[Piece]) -> usize {
    pieces
        .iter()
        .map(|piece| match piece {
            Piece::Plain(text) => text.encode_utf16().count(),
            Piece::Styled(_, inner) => units(inner),
        })
        .sum()
}

fn clip(pieces: &[Piece], left: &mut usize, out: &mut Vec<Piece>) {
    for piece in pieces {
        if *left == 0 {
            return;
        }
        match piece {
            Piece::Plain(text) => {
                let fits = |c: &char| {
                    let fits = c.len_utf16() <= *left;
                    *left = if fits { *left - c.len_utf16() } else { 0 };
                    fits
                };
                out.push(Piece::Plain(text.chars().take_while(fits).collect()));
            }
            Piece::Styled(kind, inner) => {
                let mut cut = Vec::new();
                clip(inner, left, &mut cut);
                out.push(Piece::Styled(kind.clone(), cut));
            }
        }
    }
}

impl From<&str> for Rendered {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl From<String> for Rendered {
    fn from(text: String) -> Self {
        Self { pieces: vec![Piece::Plain(text)], ..Self::default() }
    }
}

impl Rendered {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn plain(mut self, text: impl Into<Self>) -> Self {
        self.pieces.extend(text.into().pieces);
        self
    }

    #[must_use]
    pub fn bold(self, text: impl Into<Self>) -> Self {
        self.wrap(Kind::Bold, text)
    }

    #[must_use]
    pub fn italic(self, text: impl Into<Self>) -> Self {
        self.wrap(Kind::Italic, text)
    }

    #[must_use]
    pub fn underline(self, text: impl Into<Self>) -> Self {
        self.wrap(Kind::Underline, text)
    }

    #[must_use]
    pub fn strike(self, text: impl Into<Self>) -> Self {
        self.wrap(Kind::Strike, text)
    }

    #[must_use]
    pub fn spoiler(self, text: impl Into<Self>) -> Self {
        self.wrap(Kind::Spoiler, text)
    }

    #[must_use]
    pub fn code(self, text: impl Into<Self>) -> Self {
        self.wrap(Kind::Code, text)
    }

    #[must_use]
    pub fn pre(self, text: impl Into<Self>, language: impl Into<String>) -> Self {
        self.wrap(Kind::Pre(language.into()), text)
    }

    #[must_use]
    pub fn link(self, text: impl Into<Self>, url: impl Into<String>) -> Self {
        self.wrap(Kind::Link(url.into()), text)
    }

    #[must_use]
    pub fn mention(self, text: impl Into<Self>, telegram_id: i64) -> Self {
        self.wrap(Kind::Mention(telegram_id), text)
    }

    #[must_use]
    pub fn sender(message: &Message) -> Self {
        match &message.sender {
            Some(User { username: Some(username), .. }) => Self::from(format!("@{username}")),
            Some(user) => Self::new().mention(user.name.clone(), user.id),
            None => Self::new(),
        }
    }

    #[must_use]
    pub fn blockquote(self, text: impl Into<Self>, expandable: bool) -> Self {
        self.wrap(Kind::Blockquote { expandable }, text)
    }

    pub(crate) fn piece(mut self, piece: Piece) -> Self {
        self.pieces.push(piece);
        self
    }

    #[must_use]
    pub fn heading(self, text: impl Into<Self>) -> Self {
        self.wrap(Kind::Heading, text)
    }

    #[must_use]
    pub fn rule(self) -> Self {
        self.wrap(Kind::Rule, Self::new())
    }

    #[must_use]
    pub fn tap(self, button: Button) -> Self {
        self.wrap(Kind::Tap(button.action, button.style), button.text)
    }

    #[must_use]
    pub fn taps(&self) -> Vec<Button> {
        fn list(pieces: &[Piece], out: &mut Vec<Button>) {
            for piece in pieces {
                match piece {
                    Piece::Styled(Kind::Tap(action @ Action::Callback(data), style), inner) => {
                        let label = Rendered { pieces: inner.clone(), ..Rendered::default() }.text();
                        let text = format!("{label} {}", data.args()).trim_end().to_owned();
                        out.push(Button { text, action: action.clone(), style: *style });
                    }
                    Piece::Styled(_, inner) => list(inner, out),
                    Piece::Plain(_) => {}
                }
            }
        }
        let mut out = Vec::new();
        list(&self.pieces, &mut out);
        out
    }

    #[must_use]
    pub fn row(mut self, buttons: impl IntoIterator<Item = Button>) -> Self {
        self.keyboard.push(buttons.into_iter().collect());
        self
    }

    #[must_use]
    pub fn reachable(&self) -> Cow<'_, Self> {
        let refused = |button: &Button| match &button.action {
            Action::Url(url) | Action::WebApp(url) => local(url),
            Action::Callback(_) => false,
        };
        if !self.keyboard.iter().flatten().any(refused) {
            return Cow::Borrowed(self);
        }
        let mut message = Self { keyboard: Vec::new(), ..self.clone() };
        for row in &self.keyboard {
            let (links, buttons): (Vec<_>, Vec<_>) = row.iter().cloned().partition(refused);
            for Button { text, action, .. } in links {
                if let Action::Url(url) | Action::WebApp(url) = action {
                    message = message.plain(format!("\n\n{text}:\n")).code(url);
                }
            }
            if !buttons.is_empty() {
                message.keyboard.push(buttons);
            }
        }
        Cow::Owned(message)
    }

    #[must_use]
    pub fn without_preview(mut self) -> Self {
        self.widgets.push(Widget::NoPreview);
        self
    }

    #[must_use]
    pub fn no_preview(&self) -> bool {
        self.widgets.contains(&Widget::NoPreview)
    }

    #[must_use]
    pub fn document(mut self, name: impl Into<String>, data: Vec<u8>) -> Self {
        self.media = Some(Media::Document { name: name.into(), data });
        self
    }

    #[must_use]
    pub fn photo(mut self, photo: Photo) -> Self {
        self.media = Some(Media::Photo(photo));
        self
    }

    #[must_use]
    pub fn without_media(mut self) -> Self {
        self.media = None;
        self
    }

    fn wrap(mut self, kind: Kind, text: impl Into<Self>) -> Self {
        self.pieces.push(Piece::Styled(kind, text.into().pieces));
        self
    }

    #[must_use]
    pub fn fitting(&self, limit: usize) -> Cow<'_, [Piece]> {
        if units(&self.pieces) <= limit {
            return Cow::Borrowed(&self.pieces);
        }
        let mut cut = Vec::new();
        clip(&self.pieces, &mut limit.saturating_sub(1), &mut cut);
        cut.push(Piece::Plain("…".into()));
        Cow::Owned(cut)
    }

    #[must_use]
    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    #[must_use]
    pub fn keyboard(&self) -> &[Vec<Button>] {
        &self.keyboard
    }

    #[must_use]
    pub const fn media(&self) -> Option<&Media> {
        self.media.as_ref()
    }

    #[must_use]
    pub fn text(&self) -> String {
        self.sent().0
    }

    #[must_use]
    pub fn entities(&self) -> Vec<Entity> {
        self.sent().1
    }

    fn sent(&self) -> (String, Vec<Entity>) {
        let (mut text, mut spans) = (String::new(), Vec::new());
        flatten(&self.pieces, &mut text, &mut 0, &mut spans);
        let first = spans.iter().map(|s| s.1).min().unwrap_or(usize::MAX);
        let (mut lead, mut lead_bytes) = (0, 0);
        for c in text.chars().take_while(|c| c.is_whitespace()) {
            if lead >= first {
                break;
            }
            lead += c.len_utf16();
            lead_bytes += c.len_utf8();
        }
        let text = text[lead_bytes..].trim_end().to_owned();
        let end = lead + text.encode_utf16().count();
        let mut entities: Vec<Entity> = spans
            .into_iter()
            .map(|(kind, start, stop)| {
                let start = start.clamp(lead, end) - lead;
                Entity { kind, offset: start, length: (stop.clamp(lead, end) - lead).saturating_sub(start) }
            })
            .filter(|e| e.length > 0)
            .collect();
        entities.sort_by_key(|e| (e.offset, usize::MAX - e.length));
        (text, entities)
    }
}

fn flatten(pieces: &[Piece], text: &mut String, len: &mut usize, spans: &mut Vec<(Kind, usize, usize)>) {
    for piece in pieces {
        match piece {
            Piece::Plain(plain) => {
                text.push_str(plain);
                *len += plain.encode_utf16().count();
            }
            Piece::Styled(kind, inner) => {
                let start = *len;
                flatten(inner, text, len, spans);
                spans.push((kind.clone(), start, *len));
            }
        }
    }
}

impl fmt::Display for Rendered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (text, entities) = self.sent();
        writeln!(f, "{text}")?;
        let units: Vec<u16> = text.encode_utf16().collect();
        for e in &entities {
            let covered = String::from_utf16_lossy(&units[e.offset..e.offset + e.length]);
            writeln!(f, "~ {:?} {}+{} {covered:?}", e.kind, e.offset, e.length)?;
        }
        for row in &self.keyboard {
            let buttons: Vec<String> = row
                .iter()
                .map(|b| {
                    let shown = match &b.action {
                        Action::Callback(data) => format!("[{} => {data}]", b.text),
                        Action::Url(url) => format!("[{} -> {url}]", b.text),
                        Action::WebApp(url) => format!("[{} ~> {url}]", b.text),
                    };
                    if b.style == ButtonStyle::Default { shown } else { format!("{shown}:{:?}", b.style) }
                })
                .collect();
            writeln!(f, "{}", buttons.join(" "))?;
        }
        match &self.media {
            Some(Media::Document { name, data }) => writeln!(f, "document {name} ({} bytes)", data.len())?,
            Some(Media::Photo(Photo::Url(url) | Photo::Id(url))) => writeln!(f, "photo {url}")?,
            None => {}
        }
        Ok(())
    }
}

impl Markup for Rendered {
    fn plain(self, text: &str) -> Self {
        Self::plain(self, text)
    }

    fn append(self, other: Self) -> Self {
        Self::plain(self, other)
    }

    fn styled(self, style: Style, inner: Self) -> Self {
        match style {
            Style::Bold => self.bold(inner),
            Style::Italic => self.italic(inner),
            Style::Underline => self.underline(inner),
            Style::Strike => self.strike(inner),
            Style::Spoiler => self.spoiler(inner),
            Style::Code => self.code(inner),
            Style::Pre => self.pre(inner, ""),
            Style::Link(url) => self.link(inner, url),
            Style::Quote { expandable } => self.blockquote(inner, expandable),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Tr {
    i18n: Arc<I18n>,
    lang: String,
    suffix: String,
}

impl Tr {
    #[must_use]
    pub fn new(i18n: Arc<I18n>, settings: &dyn Settings) -> Self {
        let lang = match settings.get("DEFAULT_LANG") {
            Some(OptionValue::Str(lang)) => lang,
            _ => "en".into(),
        };
        Self { i18n, lang, suffix: text_setting(settings, "CMD_SUFFIX").unwrap_or_default() }
    }

    #[must_use]
    pub fn lang(&self) -> &str {
        &self.lang
    }

    #[must_use]
    pub fn suffix(&self) -> &str {
        &self.suffix
    }

    pub fn text(&self, key: &str, args: &[(&str, &str)]) -> Result<String, I18nError> {
        let text = self.i18n.text(&self.lang, key, args)?;
        Ok(if self.suffix.is_empty() { text } else { suffixed(&text, &self.suffix) })
    }

    #[must_use]
    pub fn get(&self, key: &str, args: &[(&str, &str)]) -> String {
        self.text(key, args).unwrap_or_else(|e| {
            warn!(error = %e, "i18n");
            key.to_owned()
        })
    }
}

#[must_use]
pub fn error(tr: &Tr, error: &CoreError) -> Rendered {
    if let CoreError::Upload(TaskError::Failed { key, args, .. }) = error {
        let args: Vec<(&str, &str)> = args.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        return Rendered::from(tr.get(key, &args));
    }
    let CoreError::Refused(refusal) = error else { return Rendered::from(tr.get(error.key(), &[])) };
    let args: Vec<(&str, &str)> = refusal.args.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let rendered = Rendered::from(tr.get(refusal.key, &args));
    refusal.links.iter().fold(rendered, |r, (text, url)| r.row([Button::url(text, url)]))
}

pub(crate) fn untold(tr: &Tr, error: &TransportError) -> String {
    warn!(%error, "Telegram refused a call");
    match error {
        TransportError::Flood(wait) => tr.get("tg.refused.flood", &[("seconds", &wait.as_secs().max(1).to_string())]),
        TransportError::Gone => tr.get("tg.refused.gone", &[]),
        TransportError::TooBig(limit) => tr.get("tg.refused.too_big", &[("limit", &size(*limit))]),
        _ => tr.get("tg.refused.other", &[]),
    }
}

#[cfg(test)]
mod tests;
