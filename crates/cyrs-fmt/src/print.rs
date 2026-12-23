//! Chooses where to break lines, after Oppen and Wadler.

use std::borrow::Cow;

use crate::{FormatOptions, Indent};

/// A piece of a document. A group is printed on one line if it fits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Piece<'a> {
    Text(Cow<'a, str>),
    /// A line break in a group that does not fit, else a space (`Line`) or
    /// nothing (`Soft`).
    Line,
    Soft,
    /// Always a line break, after an empty line if `true`. The groups around
    /// it do not fit.
    Break(bool),
    Open,
    Close,
    Indent,
    Dedent,
}

pub(crate) fn print(document: &[Piece<'_>], options: &FormatOptions) -> String {
    let (unit, unit_width) = match options.indent {
        Indent::Spaces(n) => (" ".repeat(n), n),
        Indent::Tabs => ("\t".to_owned(), 4),
    };
    let mut out = String::with_capacity(8 * document.len());
    let mut column = 0;
    let mut level = 0;
    // Whether each open group is broken. The document as a whole is.
    let mut broken = vec![true];
    for (at, piece) in document.iter().enumerate() {
        let is_broken = broken.last().copied().unwrap_or(true);
        match piece {
            Piece::Text(text) => {
                if column == 0 && !text.is_empty() {
                    out.extend(std::iter::repeat_n(&*unit, level));
                    column = level * unit_width;
                }
                out.push_str(text);
                match text.rsplit_once('\n') {
                    Some((_, last)) => column = width(last),
                    None => column += width(text),
                }
            }
            Piece::Line | Piece::Soft if !is_broken => {
                if *piece == Piece::Line {
                    out.push(' ');
                    column += 1;
                }
            }
            Piece::Line | Piece::Soft | Piece::Break(_) => {
                out.push('\n');
                if *piece == Piece::Break(true) {
                    out.push('\n');
                }
                column = 0;
            }
            Piece::Open => {
                // Before the first text of a line comes its indentation.
                let start = if column == 0 {
                    level * unit_width
                } else {
                    column
                };
                let room = options.width.saturating_sub(start);
                broken.push(is_broken && !fits(&document[at..], room));
            }
            Piece::Close => drop(broken.pop()),
            Piece::Indent => level += 1,
            Piece::Dedent => level -= 1,
        }
    }
    out
}

/// Whether the group that starts `rest` fits, with what is stuck to its end.
/// The group around it is broken, so its next line could be one.
fn fits(rest: &[Piece<'_>], mut room: usize) -> bool {
    let mut depth = 0;
    for piece in rest {
        let used = match piece {
            Piece::Text(text) if !text.contains('\n') => width(text),
            Piece::Text(_) | Piece::Break(_) => return depth == 0,
            Piece::Line | Piece::Soft | Piece::Close if depth == 0 => return true,
            Piece::Line => 1,
            Piece::Open => {
                depth += 1;
                0
            }
            Piece::Close => {
                depth -= 1;
                0
            }
            Piece::Soft | Piece::Indent | Piece::Dedent => 0,
        };
        match room.checked_sub(used) {
            Some(left) => room = left,
            None => return false,
        }
    }
    true
}

fn width(text: &str) -> usize {
    text.chars().count()
}
