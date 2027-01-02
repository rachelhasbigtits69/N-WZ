//! The parts every message is built from, so all screens look alike. `title`: a page's heading, which `about`
//! continues; `note`: a line below; `remark`: a closing line with an arrow; `rows`: the few lines always in sight;
//! `fields`: all others, folded until tapped, `headed` ones under their own name; `padded`: labels of one width;
//! `example`: text to copy; `facts`: joins short facts on one line; `read`: a text with markup; `switched`: a setting's
//! On or Off; `toggle`: the same on a button; `chosen`: a button that is green while it is the one in use.

use rmlx_telegram::markup;

use crate::ui::render::{Button, ButtonStyle, Kind, Piece, Rendered};

const DOT: &str = "  ·  ";
const WIDEST: usize = 18;

pub(crate) fn facts(parts: impl IntoIterator<Item = String>) -> String {
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(DOT)
}

fn padded<L: Into<Rendered>, V: Into<Rendered>>(rows: impl IntoIterator<Item = (L, V)>, mark: &str) -> Rendered {
    let rows: Vec<(String, Rendered)> = rows.into_iter().map(|(l, v)| (l.into().text(), v.into())).collect();
    let width = rows.iter().map(|(label, _)| label.chars().count()).filter(|n| *n <= WIDEST).max().unwrap_or(0);
    let mut out = Rendered::new();
    for (n, (label, value)) in rows.into_iter().enumerate() {
        let out_line = if n > 0 { out.plain("\n") } else { out };
        let label = format!("{mark}{label:<width$} ").replace(' ', "\u{a0}");
        out = out_line.code(label).plain(" ").plain(value);
    }
    out
}

impl Rendered {
    pub(crate) fn title(text: impl Into<Self>) -> Self {
        Self::new().heading(Self::from("⧉ ").plain(text))
    }

    pub(crate) fn about(self, text: impl Into<Self>) -> Self {
        match self.pieces() {
            [Piece::Styled(Kind::Heading, inner)] => {
                let inner = inner.iter().cloned().fold(Self::new(), Self::piece);
                Self::new().heading(inner.plain(" ⟩ ").plain(text))
            }
            _ => self.plain(DOT).plain(text),
        }
    }

    pub(crate) fn note(self, text: impl Into<Self>) -> Self {
        self.plain("\n").plain(text)
    }

    pub(crate) fn remark(self, text: impl Into<Self>) -> Self {
        self.plain("\n⮚ ").italic(text)
    }

    pub(crate) fn read(text: &str) -> Self {
        let read = markup::read::<Self>;
        let Some(rest) = text.strip_prefix("⧉ ") else { return read(text) };
        let (title, more) = rest.split_once('\n').unwrap_or((rest, ""));
        let r = Self::title(read(title));
        if more.is_empty() { r } else { r.note(read(more)) }
    }

    pub(crate) fn rows<L: Into<Self>, V: Into<Self>>(self, rows: impl IntoIterator<Item = (L, V)>) -> Self {
        self.plain("\n").plain(padded(rows, "❯ "))
    }

    pub(crate) fn fields<L: Into<Self>, V: Into<Self>>(self, rows: impl IntoIterator<Item = (L, V)>) -> Self {
        let inner = padded(rows, "");
        if inner.pieces().is_empty() { self } else { self.plain("\n").blockquote(inner, true) }
    }

    pub(crate) fn headed<L: Into<Self>, V: Into<Self>>(
        self,
        heading: &str,
        rows: impl IntoIterator<Item = (L, V)>,
    ) -> Self {
        let mut rows = rows.into_iter().peekable();
        if rows.peek().is_none() { self } else { self.plain("\n").bold(heading).fields(rows) }
    }

    pub(crate) fn switched(text: impl Into<Self>, on: bool) -> Self {
        if on { Self::from("⬟ ").bold(text) } else { Self::from("⬠ ").italic(text) }
    }

    pub(crate) fn example(self, text: impl Into<Self>) -> Self {
        self.plain("\n").pre(text, "")
    }
}

impl Button {
    pub(crate) fn toggle(mut self, on: bool) -> Self {
        self.text.insert_str(0, if on { "⬟ " } else { "⬠ " });
        self.chosen(on)
    }

    pub(crate) fn chosen(self, on: bool) -> Self {
        if on { self.styled(ButtonStyle::Success) } else { self }
    }
}

#[cfg(test)]
mod tests {
    use super::facts;
    use crate::ui::render::Rendered;

    #[test]
    fn a_card_shows_its_title_facts_rows_and_example() {
        let card = Rendered::title("Leech").about("Finished").note(facts(["1 GB".into(), String::new(), "2m".into()]));
        let card = card.rows([("Name", "a b"), ("Status", "Done")]).fields([("Engine", "aria2"), ("User", "Ann")]);
        insta::assert_snapshot!("card", card.remark("In your private chat").example("/leech link"));
        assert_eq!(Rendered::title("x").fields(Vec::<(&str, &str)>::new()), Rendered::title("x"));
    }
}
