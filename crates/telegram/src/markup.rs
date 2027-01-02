//! Small HTML-like markup read into Telegram entities. `Markup`: builder trait; `read`: parses known tags, leaving
//! stray or unclosed ones as plain text; `escape`, `unescape`: keep outside values from becoming markup.

use vaegram::types::Text;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Style {
    Bold,
    Italic,
    Underline,
    Strike,
    Spoiler,
    Code,
    Pre,
    Link(String),
    Quote { expandable: bool },
}

impl Style {
    fn parse(inside: &str) -> Option<Self> {
        let (name, attrs) = inside.split_once(' ').map_or((inside, ""), |(n, a)| (n, a.trim()));
        Some(match (name, attrs) {
            ("b", "") => Self::Bold,
            ("i", "") => Self::Italic,
            ("u", "") => Self::Underline,
            ("s", "") => Self::Strike,
            ("tg-spoiler", "") => Self::Spoiler,
            ("code", "") => Self::Code,
            ("pre", "") => Self::Pre,
            ("blockquote", "") => Self::Quote { expandable: false },
            ("blockquote", "expandable") => Self::Quote { expandable: true },
            ("a", attrs) => {
                let quoted = attrs.strip_prefix("href=")?;
                let quote = quoted.chars().next().filter(|q| matches!(q, '"' | '\''))?;
                let url = quoted[1..].strip_suffix(quote)?;
                Self::Link(unescape(Some(url).filter(|u| !u.is_empty() && !u.contains(quote))?))
            }
            _ => return None,
        })
    }
}

pub trait Markup: Default {
    #[must_use]
    fn plain(self, text: &str) -> Self;
    #[must_use]
    fn append(self, other: Self) -> Self;
    #[must_use]
    fn styled(self, style: Style, inner: Self) -> Self;
}

impl Markup for Text {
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

struct Open<'a, M> {
    style: Style,
    name: &'a str,
    raw: &'a str,
    inner: M,
}

#[must_use]
pub fn read<M: Markup>(text: &str) -> M {
    fn top<'r, M>(root: &'r mut M, open: &'r mut [Open<'_, M>]) -> &'r mut M {
        open.last_mut().map_or(root, |o| &mut o.inner)
    }
    let (mut root, mut open, mut rest) = (M::default(), Vec::<Open<'_, M>>::new(), text);
    while !rest.is_empty() {
        let (plain, raw) = match rest.find('<') {
            None => (rest, None),
            Some(lt) => match rest[lt + 1..].find(['<', '>']).map(|i| lt + 1 + i) {
                Some(gt) if rest.as_bytes()[gt] == b'>' => (&rest[..lt], Some(&rest[lt..=gt])),
                Some(next) => (&rest[..next], None),
                None => (rest, None),
            },
        };
        rest = &rest[plain.len() + raw.map_or(0, str::len)..];
        let parent = top(&mut root, &mut open);
        *parent = std::mem::take(parent).plain(&unescape(plain));
        let Some(raw) = raw else { continue };
        let inside = &raw[1..raw.len() - 1];
        if let Some(name) = inside.strip_prefix('/') {
            if open.last().is_some_and(|o| o.name == name)
                && let Some(closed) = open.pop()
            {
                let parent = top(&mut root, &mut open);
                *parent = std::mem::take(parent).styled(closed.style, closed.inner);
                continue;
            }
        } else if let Some(style) = Style::parse(inside) {
            let name = inside.split(' ').next().unwrap_or_default();
            open.push(Open { style, name, raw, inner: M::default() });
            continue;
        }
        let parent = top(&mut root, &mut open);
        *parent = std::mem::take(parent).plain(raw);
    }
    while let Some(unclosed) = open.pop() {
        let parent = top(&mut root, &mut open);
        *parent = std::mem::take(parent).plain(unclosed.raw).append(unclosed.inner);
    }
    root
}

#[must_use]
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use vaegram::types::Text;

    use super::{escape, read};

    #[test]
    fn known_tags_become_entities_and_the_rest_stays_text() {
        let text: Text = read("<b>Dune</b> <x> &lt;i&gt; <i>open");
        assert_eq!(text.as_str(), "Dune <x> <i> <i>open");
        assert_eq!(text.entities().len(), 1);
    }

    #[test]
    fn escaped_text_reads_back_as_it_was() {
        let text: Text = read(&escape("<b>a</b> & &lt;"));
        assert_eq!(text.as_str(), "<b>a</b> & &lt;");
        assert!(text.entities().is_empty());
    }
}
