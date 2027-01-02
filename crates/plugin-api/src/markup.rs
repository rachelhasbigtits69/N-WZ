// Builds reply markup that escapes plain text. `Text`: styled spans, links, quotes and lines; `raw` passes markup
// through unescaped; `Button`: `data` callback or `url` link buttons; `escape`: escapes plain text.

//! Text and buttons for messages.
//!
//! ```rust
//! use rmlx_plugin_api::markup::Text;
//!
//! let text = Text::default().bold("Results").line().push("a < b, ").link("site", "https://example.com");
//! assert_eq!(text.to_string(), "<b>Results</b>\na &lt; b, <a href=\"https://example.com\">site</a>");
//! ```

use std::fmt;

use crate::types::Button;

/// Message text with styles. Every method but [`raw`](Self::raw) escapes what it adds, so text from users and sites
/// can't add tags.
///
/// `into()` turns it into the `String` that [`Reply::text`](crate::types::Reply::text) takes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Text(String);

impl Button {
    /// A button that comes back to the plugin's `press`.
    ///
    /// `data` is `<plugin>:<action>` or `<plugin>:<action>:<args>`, at most 64 bytes. See
    /// [`Button::data`](field@crate::types::Button::data).
    #[must_use]
    pub fn data(text: &str, data: &str) -> Self {
        Self { text: text.into(), data: data.into(), url: None }
    }

    /// A button that opens an `http`, `https` or `tg` link.
    #[must_use]
    pub fn url(text: &str, url: &str) -> Self {
        Self { text: text.into(), data: String::new(), url: Some(url.into()) }
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

impl Text {
    /// Starts with plain text. `Text::default()` starts empty.
    #[must_use]
    pub fn plain(text: &str) -> Self {
        Self(escape(text))
    }

    /// Adds plain text.
    #[must_use]
    pub fn push(mut self, text: &str) -> Self {
        self.0.push_str(&escape(text));
        self
    }

    fn tag(mut self, tag: &str, text: &str) -> Self {
        let close = tag.split(' ').next().unwrap_or(tag);
        self.0.push_str(&format!("<{tag}>{}</{close}>", escape(text)));
        self
    }

    /// Adds bold text.
    #[must_use]
    pub fn bold(self, text: &str) -> Self {
        self.tag("b", text)
    }

    /// Adds italic text.
    #[must_use]
    pub fn italic(self, text: &str) -> Self {
        self.tag("i", text)
    }

    /// Adds underlined text.
    #[must_use]
    pub fn underline(self, text: &str) -> Self {
        self.tag("u", text)
    }

    /// Adds text with a line through it.
    #[must_use]
    pub fn strike(self, text: &str) -> Self {
        self.tag("s", text)
    }

    /// Adds text in a fixed-width font, which a tap copies.
    #[must_use]
    pub fn code(self, text: &str) -> Self {
        self.tag("code", text)
    }

    /// Adds a block in a fixed-width font.
    #[must_use]
    pub fn pre(self, text: &str) -> Self {
        self.tag("pre", text)
    }

    /// Adds text that is hidden until a tap.
    #[must_use]
    pub fn spoiler(self, text: &str) -> Self {
        self.tag("tg-spoiler", text)
    }

    /// Adds a quote.
    #[must_use]
    pub fn quote(self, text: &str) -> Self {
        self.tag("blockquote", text)
    }

    /// Adds text that opens `url`.
    #[must_use]
    pub fn link(self, text: &str, url: &str) -> Self {
        self.tag(&format!("a href=\"{}\"", escape(url)), text)
    }

    /// Starts a new line.
    #[must_use]
    pub fn line(mut self) -> Self {
        self.0.push('\n');
        self
    }

    /// Adds markup as it is. Never give it text from a user, a site or the AI.
    #[must_use]
    pub fn raw(mut self, markup: &str) -> Self {
        self.0.push_str(markup);
        self
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<Text> for String {
    fn from(text: Text) -> Self {
        text.0
    }
}

#[cfg(test)]
mod tests {
    use super::Text;

    #[test]
    fn plain_text_is_escaped_and_tags_are_closed() {
        assert_eq!(Text::plain("<a>").to_string(), "&lt;a&gt;");
        let text = Text::default().bold("R&D").line().link("x\"y", "https://a.test/?q=\"1\"").spoiler("s");
        assert_eq!(
            text.to_string(),
            "<b>R&amp;D</b>\n<a href=\"https://a.test/?q=&quot;1&quot;\">x&quot;y</a><tg-spoiler>s</tg-spoiler>"
        );
    }
}
