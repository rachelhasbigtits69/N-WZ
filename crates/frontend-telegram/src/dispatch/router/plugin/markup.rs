//! Renders a plugin's reply: allowed markup becomes entities, the rest stays text; button data must belong to the
//! plugin. `plugin_reply`: renders, defusing AI text without link preview; `valid_url`: accepts only `http`, `https`
//! or `tg` links.

use std::borrow::Cow;

use rmlx_types::Reply;
use thiserror::Error;
use tracing::warn;

use crate::commands::ai::defuse;
use crate::dispatch::callback::Data;
use crate::ui::render::{Button, Rendered};

#[derive(Debug, Error)]
#[error("button data `{0}` isn't the plugin's own")]
pub struct ForeignButton(pub String);

fn valid_url(link: &str) -> Option<&str> {
    let text = link.trim();
    let scheme = ["http://", "https://", "tg://"]
        .into_iter()
        .find(|scheme| text.get(..scheme.len()).is_some_and(|head| head.eq_ignore_ascii_case(scheme)));
    let rest = scheme.and_then(|_| text.split_once("://"))?.1;
    (!rest.is_empty() && !rest.starts_with(['/', '?', '#']) && !text.chars().any(char::is_whitespace)).then_some(text)
}

pub fn plugin_reply(plugin: &str, reply: &Reply, ai: bool) -> Result<Rendered, ForeignButton> {
    let text = if ai { Cow::Owned(defuse(&reply.text)) } else { Cow::Borrowed(reply.text.as_str()) };
    let read = rmlx_telegram::markup::read::<Rendered>(&text);
    let read = if ai { read.without_preview() } else { read };
    reply.buttons.iter().try_fold(read, |rendered, row| {
        let row = row
            .iter()
            .filter_map(|b| match &b.url {
                Some(url) => valid_url(url).map(|url| Ok(Button::url(&b.text, url))).or_else(|| {
                    warn!(plugin, "dropping button {:?} with unusable url {url:?}", b.text);
                    None
                }),
                None => match Data::parse(&b.data) {
                    Ok(data) if data.area() == plugin => Some(Ok(Button::callback(&b.text, data))),
                    _ => Some(Err(ForeignButton(b.data.clone()))),
                },
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(if row.is_empty() { rendered } else { rendered.row(row) })
    })
}

#[cfg(test)]
mod tests {
    use rmlx_types::Reply;

    use super::plugin_reply;
    use crate::dispatch::callback::Data;
    use crate::ui::render::{Action, Kind};

    #[test]
    fn a_plugin_reply_renders_its_markup_and_keeps_everything_else_as_text() {
        let reply = |text: &str, data: &str| Reply {
            text: text.into(),
            buttons: vec![vec![rmlx_types::Button { text: "Again".into(), data: data.into(), url: None }]],
            ..Reply::default()
        };
        let text = concat!(
            "<b>Dune <i>2021</i></b> &lt;a href=x&gt;y&lt;/a&gt;.mkv <a>.txt <x> <tg-spoiler>twist</tg-spoiler>",
            r#" <a href="https://imdb.com/t?a=1&amp;b=2">IMDb</a> <a href='https://mydramalist.com/x'>MDL</a>"#,
            r#" <a href='y">z</a> </b> <code>a < b</code> <u>open"#,
        );
        let r = plugin_reply("imdb", &reply(text, "imdb:again:2"), false).unwrap();
        assert_eq!(
            r.text(),
            r#"Dune 2021 <a href=x>y</a>.mkv <a>.txt <x> twist IMDb MDL <a href='y">z</a> </b> a < b <u>open"#,
            "escaped, unknown, stray and unclosed tags stay text"
        );
        let kinds: Vec<Kind> = r.entities().into_iter().map(|e| e.kind).collect();
        let link = Kind::Link("https://imdb.com/t?a=1&b=2".into());
        let single = Kind::Link("https://mydramalist.com/x".into());
        assert_eq!(kinds, [Kind::Bold, Kind::Italic, Kind::Spoiler, link, single, Kind::Code]);
        assert_eq!(r.keyboard()[0][0].text, "Again");
        for foreign in ["other:again", "imdbx:again", "imdb", ""] {
            assert_eq!(plugin_reply("imdb", &reply("", foreign), false).unwrap_err().0, foreign);
        }
    }

    #[test]
    fn a_url_button_renders_and_an_unusable_link_drops_its_button() {
        let button = |text: &str, url: Option<&str>| rmlx_types::Button {
            text: text.into(),
            data: String::new(),
            url: url.map(str::to_owned),
        };
        let reply = Reply {
            text: String::new(),
            buttons: vec![vec![
                rmlx_types::Button { text: "Again".into(), data: "imdb:again:2".into(), url: None },
                button("IMDb", Some("https://imdb.com/t")),
                button("Bad", Some("javascript:x")),
            ]],
            ..Reply::default()
        };
        let r = plugin_reply("imdb", &reply, false).unwrap();
        assert_eq!(
            r.keyboard()[0].iter().map(|b| b.action.clone()).collect::<Vec<_>>(),
            [Action::Callback(Data::parse("imdb:again:2").unwrap()), Action::Url("https://imdb.com/t".into())]
        );
    }

    #[test]
    fn a_reply_of_a_plugin_granted_ai_is_defused() {
        let reply = Reply {
            text: r#"@admin /restart <a href="tg://user?id=1">you</a> https://x.example/?q=1"#.into(),
            ..Reply::default()
        };
        let r = plugin_reply("ask", &reply, true).unwrap();
        assert!(r.no_preview());
        assert_eq!(r.text(), "@\u{2060}admin /\u{2060}restart you https://x.example/?q=1");
        let links: Vec<Kind> = r.entities().into_iter().map(|e| e.kind).collect();
        assert_eq!(links, [Kind::Link("tg:\u{2060}//user?id=1".into())], "no live tg:// link");
        let plain = plugin_reply("ask", &reply, false).unwrap();
        assert!(!plain.no_preview() && plain.text().starts_with("@admin /restart"));
    }
}
