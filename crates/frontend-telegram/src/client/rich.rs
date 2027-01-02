//! Messages as Telegram's rich blocks. `wanted`: whether a message has parts only a rich one can show; `blocks`: a
//! heading, folded quotes, code, lines and paragraphs, with buttons inside the text; outside text stays plain text, and
//! a button to this computer becomes a link, as Telegram refuses such buttons; `inline`, `flush`: a paragraph's text.

use vaegram::types::{InlineAction, RichBlock, RichButtonStyle, RichText, TextButton, WebAppInfo};

use crate::client::vaegram::text;
use crate::ui::render::{Action, ButtonStyle, Kind, Piece, local};

pub(super) fn wanted(pieces: &[Piece]) -> bool {
    pieces.iter().any(|piece| match piece {
        Piece::Plain(_) => false,
        Piece::Styled(Kind::Heading | Kind::Rule | Kind::Tap(..) | Kind::Blockquote { expandable: true }, _) => true,
        Piece::Styled(_, inner) => wanted(inner),
    })
}

pub(super) fn blocks(pieces: &[Piece]) -> Vec<RichBlock> {
    let (mut out, mut line) = (Vec::new(), Vec::new());
    for piece in pieces {
        let block = match piece {
            Piece::Styled(Kind::Heading, inner) => RichBlock::heading(4, inline(inner)),
            Piece::Styled(Kind::Rule, _) => RichBlock::divider(),
            Piece::Styled(Kind::Pre(language), inner) => RichBlock::preformatted(text(inner), language.as_str()),
            Piece::Styled(Kind::Blockquote { expandable: true }, inner) => {
                RichBlock::expandable_blockquote(blocks(inner))
            }
            Piece::Styled(Kind::Blockquote { .. }, inner) => RichBlock::blockquote(blocks(inner)),
            other => {
                line.push(other.clone());
                continue;
            }
        };
        flush(&mut line, &mut out);
        out.push(block);
    }
    flush(&mut line, &mut out);
    out
}

fn flush(line: &mut Vec<Piece>, out: &mut Vec<RichBlock>) {
    while let Some(Piece::Plain(first)) = line.first_mut() {
        *first = first.trim_start().to_owned();
        if !first.is_empty() {
            break;
        }
        line.remove(0);
    }
    while let Some(Piece::Plain(last)) = line.last_mut() {
        last.truncate(last.trim_end().len());
        if !last.is_empty() {
            break;
        }
        line.pop();
    }
    if !line.is_empty() {
        out.push(RichBlock::paragraph(inline(line)));
        line.clear();
    }
}

fn inline(pieces: &[Piece]) -> RichText {
    let part = |piece: &Piece| -> RichText {
        if let Piece::Styled(Kind::Tap(action, style), inner) = piece
            && let Some(button) = tap(action, *style, inner)
        {
            return button.into();
        }
        RichText::from(text(std::slice::from_ref(piece)))
    };
    pieces.iter().map(part).collect::<Vec<RichText>>().into()
}

fn tap(action: &Action, style: ButtonStyle, inner: &[Piece]) -> Option<TextButton> {
    let action = match action {
        Action::Url(url) | Action::WebApp(url) if local(url) => return None,
        Action::Callback(data) => InlineAction::Callback(data.to_string()),
        Action::Url(url) => InlineAction::Url(url.clone()),
        Action::WebApp(url) => InlineAction::WebApp(WebAppInfo::new(url)),
    };
    let style = match style {
        ButtonStyle::Default => RichButtonStyle::Default,
        ButtonStyle::Primary => RichButtonStyle::Primary,
        ButtonStyle::Success => RichButtonStyle::Success,
        ButtonStyle::Danger => RichButtonStyle::Danger,
    };
    Some(TextButton::new(text(inner)).action(action).ok()?.style(style))
}

#[cfg(test)]
mod tests {
    use vaegram::types::RichBlockKind;

    use super::{blocks, wanted};
    use crate::ui::render::{Button, Rendered};

    #[test]
    fn a_title_rows_quotes_and_buttons_become_their_own_blocks() {
        let tap = |url: &str| Rendered::new().tap(Button::url("Watch", url));
        let page = Rendered::title("Leech").rows([("Name", "<b>x</b>")]).fields([("Time", "1s")]);
        let page = page.plain("\n\n").plain(tap("https://a.b/c")).rule().plain("\n").plain(tap("http://localhost/c"));
        let kinds: Vec<&str> = blocks(page.pieces())
            .iter()
            .map(|block| match block.kind() {
                RichBlockKind::Heading { .. } => "heading",
                RichBlockKind::Divider => "line",
                RichBlockKind::Paragraph(_) => "text",
                _ => "quote",
            })
            .collect();
        assert_eq!(kinds, ["heading", "text", "quote", "text", "line", "text"]);
        assert!(wanted(page.pieces()) && !wanted(Rendered::from("Saved.").pieces()));
        let shown = format!("{:?}", blocks(page.pieces()));
        assert!(shown.contains("<b>x</b>"), "a name never turns into markup");
        assert_eq!(shown.matches("TextButton(").count(), 1, "a button to this computer is a link");
    }
}
