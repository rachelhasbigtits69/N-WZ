//! Buttons added to a finished task's message. `of`: the `SOURCE_LINK` button and the owner's `EXTRA_BUTTONS`; `send`:
//! sends with them, and without them if Telegram refuses one; `source`, `open`: the source's link, only when nothing in
//! it can be a password, token or user name; `hide`: blanks a task's name and link in a failure's text.

use rmlx_engine::core::tasks::TaskInfo;
use rmlx_types::py_literal::{self, PyValue};
use rmlx_types::{ChatRef, Origin, Source};
use tracing::warn;

use crate::client::transport::{MessageRef, TransportError};
use crate::dispatch::handler::Ctx;
use crate::settings::text_setting;
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};
use crate::ui::status::link;
use crate::ui::unfinished::on;

const MOST: usize = 20;
const KEYS: [&str; 13] =
    ["id", "v", "list", "export", "p", "t", "page", "folder", "file", "lang", "q", "confirm", "usp"];
const PUBLIC: [&str; 5] = ["drive.google.com", "docs.google.com", "t.me", "youtube.com", "www.youtube.com"];

pub(super) struct Buttons {
    pub(super) all: Vec<Button>,
    pub(super) extra: Vec<Button>,
}

pub(super) fn of(ctx: &Ctx, tr: &Tr, task: &TaskInfo) -> Buttons {
    let own: Vec<String> = ["BASE_URL", "STREAM_BASE_URL", "HYDRA_IP"]
        .iter()
        .filter_map(|key| text_setting(&*ctx.config, key))
        .filter_map(|url| Some(web(&url)?.0.to_owned()))
        .collect();
    let extra = extra(&text_setting(&*ctx.config, "EXTRA_BUTTONS").unwrap_or_default());
    let source = on(ctx, "SOURCE_LINK").then(|| source(task, &own)).flatten();
    let source = source.map(|url| Button::url(tr.get("tg_done.extra.source", &[]), url).styled(ButtonStyle::Primary));
    Buttons { all: source.into_iter().chain(extra.iter().cloned()).collect(), extra }
}

fn extra(text: &str) -> Vec<Button> {
    let Ok(PyValue::Dict(pairs)) = py_literal::parse(text) else { return Vec::new() };
    let button = |(name, url): (PyValue, PyValue)| match (name, url) {
        (PyValue::Str(name), PyValue::Str(url)) if !name.trim().is_empty() && web(&url).is_some() => {
            Some(Button::url(name, url))
        }
        _ => None,
    };
    pairs.into_iter().filter_map(button).take(MOST).collect()
}

pub(super) async fn send(
    ctx: &Ctx,
    to: ChatRef,
    reply_to: Option<i64>,
    rendered: &Rendered,
    buttons: &[Button],
) -> Result<MessageRef, TransportError> {
    let full = buttons.chunks(2).fold(rendered.clone(), |r, row| r.row(row.iter().cloned()));
    match super::late::send(ctx, to, reply_to, &full).await {
        Err(error @ TransportError::BadButtons) if !buttons.is_empty() => {
            warn!(%error, "a finished message is sent again without its source and extra buttons");
            super::late::send(ctx, to, reply_to, rendered).await
        }
        done => done,
    }
}

fn web(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let (host, tail) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let plain = host.contains('.') && !host.contains('@') && !url.contains(char::is_whitespace);
    plain.then_some((host, tail))
}

fn source(task: &TaskInfo, own: &[String]) -> Option<String> {
    if task.opts.auth.is_some() || !task.opts.headers.is_empty() {
        return None;
    }
    match &task.source {
        Source::Url(url) => open(url.expose(), own),
        Source::MegaLink(url) => Some(url.expose()).filter(|u| web(u).is_some() && !u.contains("#P!")).map(Into::into),
        Source::Magnet(magnet) => {
            let hash = magnet.split(['?', '&']).find_map(|part| part.strip_prefix("xt="))?;
            let plain = hash.bytes().all(|b| b.is_ascii_alphanumeric() || b == b':');
            plain.then(|| format!("https://t.me/share/url?url=magnet:?xt={hash}"))
        }
        Source::TgPublic { username, message, .. } => Some(format!("https://t.me/{username}/{message}")),
        Source::TgMessage { chat, message, .. } => link(&Origin::Telegram { chat: *chat, message: *message }),
        Source::GDriveId(id) => {
            let plain = id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
            plain.then(|| format!("https://drive.google.com/open?id={id}"))
        }
        _ => None,
    }
}

fn open(url: &str, own: &[String]) -> Option<String> {
    let (host, tail) = web(url)?;
    let name = host.split(':').next().unwrap_or_default();
    let address = name.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    if address || tail.contains('#') || own.iter().any(|o| o.eq_ignore_ascii_case(host)) {
        return None;
    }
    let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
    let public = PUBLIC.iter().any(|p| p.eq_ignore_ascii_case(name));
    let clean = |text: &str| public || !secret(text);
    let paths = !path.contains([':', '@', ';']) && !path.contains("getnzb") && path.split('/').all(clean);
    let queries = query.split('&').filter(|pair| !pair.is_empty()).all(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        KEYS.contains(&key.to_ascii_lowercase().as_str()) && clean(value)
    });
    (paths && queries).then(|| url.to_owned())
}

fn secret(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric()).any(|run| {
        run.len() >= 20 && run.bytes().any(|b| b.is_ascii_digit()) && run.bytes().any(|b| b.is_ascii_alphabetic())
    })
}

pub(super) fn hide(task: &TaskInfo, text: &str) -> String {
    let link = match &task.source {
        Source::Url(url) | Source::MegaLink(url) => url.expose(),
        Source::Magnet(text) | Source::RclonePath(text) | Source::GDriveId(text) => text,
        _ => "",
    };
    let named = task.opts.name.as_deref().unwrap_or_default();
    let hidden = [link, task.name.as_str(), named].into_iter().filter(|hidden| hidden.len() > 2);
    hidden.fold(text.to_owned(), |text, hidden| text.replace(hidden, "***"))
}

#[cfg(test)]
mod tests {
    use super::{extra, open, send};
    use crate::client::transport::{Sent, TransportError};
    use crate::testing::{Harness, OWNER};
    use crate::ui::render::{Button, Rendered};

    #[tokio::test]
    async fn only_refused_buttons_are_left_out() {
        let h = Harness::new("").await;
        let to = rmlx_types::ChatRef { chat: OWNER, thread: None };
        let (text, buttons) = (Rendered::from("done"), [Button::url("x", "https://a.b")]);
        let lost = TransportError::Failed("timed out".into());
        h.fake.fail_next(OWNER, lost.clone());
        assert_eq!(send(&h.ctx, to, None, &text, &buttons).await, Err(lost), "it may have arrived");
        assert!(h.fake.take().is_empty());
        h.fake.fail_next(OWNER, TransportError::BadButtons);
        send(&h.ctx, to, None, &text, &buttons).await.unwrap();
        assert!(matches!(&h.fake.take()[..], [Sent::Send { rendered, .. }] if *rendered == text));
    }

    #[test]
    fn a_link_that_may_carry_a_secret_gets_no_button() {
        let own = ["bot.example.com".to_owned()];
        for plain in [
            "https://example.com/files/Movie.2024.1080p.mkv",
            "http://example.com:8080/a?id=5&lang=en",
            "https://drive.google.com/file/d/1AbCdEfGhIjKlMnOpQrStUvWxYz012345/view?usp=sharing",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        ] {
            assert_eq!(open(plain, &own).as_deref(), Some(plain));
        }
        for secret in [
            "https://me:pw@example.com/f",
            "https://example.com/f::password",
            "https://example.com/f?token=abc",
            "https://example.com/f?id=0123456789abcdef0123456789",
            "https://example.com/dl/9f8e7d6c5b4a39281706f5e4/f.zip",
            "https://api.telegram.org/file/bot123:AA/f",
            "https://example.com/f#key=1",
            "http://10.0.0.4/f",
            "http://localhost/f",
            "https://bot.example.com/f",
            "https://nzb.example/getnzb/api/12",
        ] {
            assert_eq!(open(secret, &own), None, "{secret}");
        }
    }

    #[test]
    fn extra_buttons_need_a_name_and_a_web_link() {
        let made =
            extra("{'Channel': 'https://t.me/x', 'Bad': 'javascript:1', '': 'https://t.me/y', 'No': 'https://x'}");
        assert_eq!(made.iter().map(|b| b.text.as_str()).collect::<Vec<_>>(), ["Channel"]);
        assert!(extra("").is_empty());
    }
}
